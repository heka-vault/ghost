//! A speech endpoint finishes a piece of text, never a command. Own the
//! literal until a local finish or cancel at a speech boundary. No clock or model
//! can turn a continuation into a request.
use super::*;

pub(super) struct Dictation {
    window: Option<(u64, seat::FieldRef)>,
    text: Option<seat::TypedText>,
    last: usize,
    /// When the previous piece ended: the pause before the next one.
    ended: Option<Instant>,
}

fn focused(view: &View) -> Option<(u64, seat::FieldRef)> {
    let field = view
        .focused_field
        .filter(|f| f.surface != 0 && !f.protected)?;
    let mut focused = view.windows.iter().filter(|w| w.focused && w.id != 0);
    let id = focused.next()?.id;
    focused.next().is_none().then_some((id, field))
}

/// The seat knows what it inserted, but its surface id survives clearing
/// the editor. Match the draft locally too. No text in the receipt or log.
pub(super) struct Draft {
    pub typed: seat::Typed,
    pub window: Option<u64>,
    /// Only a verified whole-field draft can survive losing keyboard focus.
    pub whole: bool,
    /// Used only for the seat's exact comparison. Erased with the draft
    /// and never included in the receipt, journal or decision inputs.
    inserted: seat::TypedText,
    words: Vec<[u8; 32]>,
    pub before: std::collections::HashSet<[u8; 32]>,
}

impl Draft {
    pub(super) fn new(typed: seat::Typed, text: &str) -> Self {
        Self {
            typed,
            window: None,
            whole: false,
            inserted: seat::TypedText(text.to_owned()),
            words: normal(text).split_whitespace().map(fingerprint).collect(),
            before: Default::default(),
        }
    }

    /// Return whether an earlier view was invalidated by refocusing. A
    /// renewed read never creates another delivery receipt.
    pub(super) async fn recheck(&self, controls: &mut dyn Controls) -> Result<bool, &'static str> {
        const CHANGED: &str = "I couldn't confirm the original reply. I didn't send it.";
        let desktop = controls.world();
        // An editor may still report its state from before the last
        // insert. Ask the seat to refresh it before refusing an empty
        // draft. Only a previously proved whole draft may be refocused.
        let stale = desktop
            .as_ref()
            .and_then(|d| d.field)
            .is_some_and(|f| f.nonempty == Some(false) && f.surface == self.typed.field.surface);
        if !self.whole && !stale {
            return Ok(false);
        }
        let d = desktop.ok_or(CHANGED)?;
        let id = self.owner(Some(&d)).ok_or(CHANGED)?;
        if d.focused != Some(id) || d.generation != self.typed.generation {
            return Err(CHANGED);
        }
        let (_, field) = work::field_near(controls, None, Some("reply"))
            .await?
            .ok_or(CHANGED)?;
        if self.typed.field != field
            || self.inserted.0.trim().is_empty()
            || !work::holds(controls, &self.inserted.0, (d.generation, id)).await
        {
            return Err(CHANGED);
        }
        // The model notification can lag the comparison. Never suppress
        // the empty-field check in bound(), even on a refreshed answer.
        let until = Instant::now() + Duration::from_millis(300);
        loop {
            let current = controls
                .world()
                .filter(|now| now.generation == d.generation && now.focused == Some(id))
                .and_then(|now| now.field)
                .filter(|f| {
                    !f.protected
                        && f.surface == field.surface
                        && f.window.is_none_or(|owner| owner == id)
                })
                .ok_or(CHANGED)?;
            if current.nonempty != Some(false) {
                return Ok(d.field.is_none() || stale);
            }
            if Instant::now() >= until {
                return Err(CHANGED);
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    }

    pub(super) fn owner(&self, desktop: Option<&world::Desktop>) -> Option<u64> {
        self.window.or_else(|| {
            let d = desktop?;
            let field = d.field?;
            (field.surface == self.typed.field.surface && !field.protected)
                .then_some(field.window.or(d.focused))?
        })
    }

    /// Only contradict a verified receipt on positive evidence. An unreadable
    /// editor, a partial page or unchanged surrounding text says nothing.
    fn consistent(&self, view: &View, window: u64, number: u64) -> bool {
        if view.partial || view.readings.is_empty() {
            return true;
        }
        let Some(button) = view.labels.iter().find(|l| l.number == number) else {
            return false;
        };
        let Some(index) = view
            .readings
            .iter()
            .position(|l| normal(l) == normal(&button.words))
        else {
            return true;
        };
        // Read the new lines leading up to the submission control. Stop at
        // the old page, another button, or the edge of the draft's window.
        let mut visible = std::collections::HashSet::new();
        for line in view.readings[..index].iter().rev() {
            let line = normal(line);
            if line.is_empty() || matches!(line.as_str(), "masked" | "redacted" | "protected") {
                return true;
            }
            if self.before.contains(&fingerprint(&line))
                || view.labels.iter().any(|l| {
                    normal(&l.words) == line
                        && view.controls.iter().any(|c| {
                            c.number == l.number
                                && (c.boxed || c.window.is_some_and(|id| id != window))
                        })
                })
            {
                break;
            }
            visible.extend(line.split_whitespace().map(fingerprint));
        }
        if visible.is_empty() || self.words.is_empty() {
            return true;
        }
        let shared = self.words.iter().filter(|w| visible.contains(*w)).count();
        shared * 3 >= self.words.len()
    }

    /// ClickIf checks the keyboard destination and generation again at
    /// the seat, including on a renewed ticket after a caret blink.
    pub(super) fn bound(&self, view: &View, number: u64, desktop: Option<&world::Desktop>) -> bool {
        // A client which supplies surrounding text can positively report
        // an empty draft. Unknown contents keep the receipt valid. The
        // worker still checks the generation and field at delivery.
        let destination = match desktop {
            Some(d) => d.field.and_then(|f| {
                if f.protected || f.surface == 0 || f.nonempty == Some(false) {
                    return None;
                }
                let id = f.window.or(d.focused)?;
                (Some(id) == d.focused).then_some((
                    id,
                    seat::FieldRef {
                        surface: f.surface,
                        protected: false,
                    },
                ))
            }),
            None => focused(view),
        };
        let Some((window, field)) = destination else {
            return false;
        };
        let mut controls = view.controls.iter().filter(|c| c.number == number);
        self.typed.nonempty
            && self.typed.field == field
            && self.window.is_none_or(|id| id == window)
            && controls.next().is_some_and(|c| c.window == Some(window))
            && controls.next().is_none()
            && (desktop.is_some() || self.consistent(view, window, number))
    }
}

/// Like the voice-note opener, keep case, punctuation and all text after
/// the opening. An empty or invalid payload still enters literal mode.
pub(super) fn opening(words: &str) -> Option<&str> {
    static ADDRESS: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
            r"(?i)^\s*(?:(?:(?:hey|okay|ok)\W+)?ghost\b\W*)?(?:(?:please|could you|can you)\b\W*)?",
        )
        .unwrap()
    });
    static SHORT: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
            r"(?i)^(?:(?:write|type)\W+this\b|(?:write|dictate)\b[.!?, ]*$)[\s,.:;!?…—–]*",
        )
        .unwrap()
    });
    let words = &words[ADDRESS.find(words)?.end()..];
    if let Some((_, rest)) = ghost_voice::wakeword::dictation_opening(words) {
        return Some(rest);
    }
    Some(&words[SHORT.find(words)?.end()..])
}

use control::{Meaning, Said};

/// A sentence, then a whole control, in one utterance ("Text with café.
/// Ghost, stop dictating."). The sentence is payload. Deterministic: the
/// boundary inside the utterance is the person's own.
fn suffix(words: &str) -> Option<(&str, Meaning)> {
    for (i, c) in words
        .char_indices()
        .filter(|(_, c)| ".!?…—–,;:\n".contains(*c))
    {
        let after = &words[i + c.len_utf8()..];
        if !after.starts_with(char::is_whitespace) && !"…—–\n".contains(c) {
            continue;
        }
        if let Some(end) = control::exact(after) {
            let cut = if ".!?…".contains(c) {
                i + c.len_utf8()
            } else {
                i
            };
            let payload = words[..cut].trim_end();
            // A name, or a lead word before a comma ("Okay, that's all."),
            // belongs to the control, not the text.
            let lead =
                c == ',' && ghost_infer::wake::OPENING_LEAD.contains(&normal(payload).as_str());
            return Some((
                if lead || control::name_only(payload) {
                    ""
                } else {
                    payload
                },
                end,
            ));
        }
    }
    None
}

/// The local reading of a whole utterance as an ending, for the replay
/// harness and the typed path: a control said alone after a pause.
pub(super) fn finish(words: &str) -> bool {
    let alone = Said {
        words,
        written: "",
        pause: Some(control::PAUSE),
        literal: true,
        named_before: false,
    };
    control::local(&alone) == Meaning::Finish || matches!(suffix(words), Some((_, Meaning::Finish)))
}

impl Dictation {
    fn append(&mut self, piece: &str) {
        if piece.trim().is_empty() {
            return;
        }
        let Some(text) = &mut self.text else { return };
        let Some(next) = seat::literal(piece)
            .filter(|next| text.0.len() + usize::from(!text.0.is_empty()) + next.0.len() <= 4000)
        else {
            self.text = None;
            return;
        };
        self.last = text.0.len();
        if !text.0.is_empty() {
            text.0.push(' ')
        }
        text.0.push_str(&next.0);
    }

    fn written(&self) -> &str {
        self.text.as_ref().map_or("", |t| t.0.as_str())
    }

    /// Apply one decision. A control ends the recording; a name said just
    /// before it, as its own piece, goes with it.
    fn settle(&mut self, prefix: &str, meaning: Meaning, quick: bool) -> Option<Meaning> {
        if meaning == Meaning::Text || meaning == Meaning::Request {
            self.append(prefix);
            return None;
        }
        if prefix.is_empty()
            && quick
            && let Some(text) = &mut self.text
            && control::name_only(&text.0[self.last..])
        {
            text.0.truncate(self.last);
        }
        self.append(prefix);
        Some(meaning)
    }
}

#[cfg(test)]
pub(super) fn replay_insert(segments: &[&str]) -> Option<String> {
    let (first, rest) = segments.split_first()?;
    let mut d = Dictation {
        window: None,
        text: Some(seat::TypedText(String::new())),
        last: 0,
        ended: None,
    };
    let opening = opening(first)?;
    let mut end = match suffix(opening).filter(|(before, _)| !before.is_empty()) {
        Some((before, m)) => d.settle(before, m, false),
        None => d.settle(opening, Meaning::Text, false),
    };
    for piece in rest {
        if end.is_some() {
            return None;
        }
        end = match suffix(piece) {
            Some((before, m)) => d.settle(before, m, true),
            None => {
                let said = Said {
                    words: piece,
                    written: d.written(),
                    pause: Some(control::PAUSE),
                    literal: true,
                    named_before: false,
                };
                let m = control::local(&said);
                d.settle(if m == Meaning::Text { piece } else { "" }, m, false)
            }
        };
    }
    (end == Some(Meaning::Finish))
        .then(|| d.text.map(|t| t.0.clone()))
        .flatten()
}

pub(super) enum Piece {
    More,
    /// The local Stop, decided from what the person meant.
    Stop,
    Insert(Task),
    End(&'static str),
}

async fn editor(controls: &mut dyn Controls) -> Option<View> {
    if let Some(d) = snapshot::get(controls).await {
        return Some(snapshot::view(&d));
    }
    observe(controls, Scope::Focused).await
}

impl Desk {
    pub(super) async fn bubble(&mut self, controls: &mut dyn Controls, text: &str) {
        let preview = seat::literal(text).unwrap_or_else(|| seat::TypedText("Dictating…".into()));
        if let Some(SeatReply::Done(d)) = controls.seat(Request::Bubble(Some(preview))).await
            && d.outcome == Outcome::Verified
        {
            self.bubbles += 1;
        }
        self.bubbling = true;
    }

    pub(super) async fn capture(
        &mut self,
        controls: &mut dyn Controls,
        recording: &mut Option<Dictation>,
        heard: &Utterance,
    ) -> Option<Piece> {
        let words = &heard.words;
        let mut piece = words.as_str();
        let starting = recording.is_none();
        if starting {
            piece = opening(words)?;
            self.draft_until = None;
            self.durations = None;
            self.readback = None;
            self.draft = None;
            let window = match work::field(controls, None).await {
                Ok(None) => editor(controls).await.as_ref().and_then(focused),
                Ok(window) => window,
                Err(line) => {
                    // Keep swallowing literal speech until the person
                    // finishes, even though the insert is now cancelled.
                    *recording = Some(Dictation {
                        window: None,
                        text: None,
                        last: 0,
                        ended: Some(heard.endpoint),
                    });
                    return Some(Piece::End(line));
                }
            };
            *recording = Some(Dictation {
                window,
                text: Some(seat::TypedText(String::new())),
                last: 0,
                ended: None,
            });
        }
        let invalid = |d: &Dictation| d.text.is_none();
        let decided = if starting {
            // A control inside the opening needs a payload before it.
            let d = recording.as_mut()?;
            match suffix(piece).filter(|(before, _)| !before.is_empty()) {
                Some((before, m)) => d.settle(before, m, false),
                None => d.settle(piece, Meaning::Text, false),
            }
        } else {
            // The words show at once; a control is withdrawn below.
            let shown = if invalid(recording.as_ref()?) {
                "Dictation too long or invalid"
            } else {
                piece
            };
            self.bubble(controls, shown).await;
            let d = recording.as_ref()?;
            let pause = d.ended.map(|at| heard.began.saturating_duration_since(at));
            let quick = pause.is_some_and(|p| p < control::PAUSE);
            if let Some((before, m)) = suffix(piece) {
                recording.as_mut()?.settle(before, m, quick)
            } else {
                let said = Said {
                    words: piece,
                    written: d.written(),
                    pause,
                    literal: true,
                    named_before: quick
                        && control::name_only(d.written().get(d.last..).unwrap_or_default()),
                };
                let decision = self.writing(controls.world(), &said).await;
                self.decided = Some(decision);
                let text = if decision.meaning == Meaning::Text {
                    piece
                } else {
                    ""
                };
                recording.as_mut()?.settle(text, decision.meaning, quick)
            }
        };
        if let Some(end) = decided {
            // The decision is not carried into the next request's trace.
            self.decided = None;
            let recording = recording.take()?;
            self.bubbling = false;
            let _ = controls.seat(Request::Bubble(None)).await;
            match end {
                Meaning::Stop => return Some(Piece::Stop),
                Meaning::Cancel => {
                    controls.cancel();
                    return Some(Piece::End("Dictation cancelled. I didn't type anything."));
                }
                _ => {}
            }
            let Some(text) = recording.text.filter(|t| !t.0.trim().is_empty()) else {
                return Some(Piece::End(
                    "I couldn't use that dictation. I didn't type anything.",
                ));
            };
            let view = editor(controls).await;
            if recording.window.is_none() || recording.window != view.as_ref().and_then(focused) {
                return Some(Piece::End(
                    "I couldn't confirm the original text field. I didn't type anything.",
                ));
            }
            self.before_edit = view
                .iter()
                .flat_map(rows)
                .map(|line| fingerprint(&normal(line)))
                .collect();
            return Some(Piece::Insert(Task::Type(text)));
        }
        let dictation = recording.as_mut()?;
        dictation.ended = Some(heard.endpoint);
        if starting {
            let shown = if invalid(dictation) {
                "Dictation too long or invalid"
            } else {
                piece
            };
            self.bubble(controls, shown).await;
        }
        let decided = self.decided.take();
        if let Some(tx) = &self.traces {
            let _ = tx.send(Trace {
                kind: "dictating",
                endpoint_ns: mono(heard.endpoint),
                final_ns: mono(heard.recognized),
                understand_ns: decided.map_or(0, |d| d.at_ns),
                jev: decided
                    .map(|d| vec![format!("writing={:?} by={:?}", d.meaning, d.by)])
                    .unwrap_or_default(),
                feedback_ns: now_ns(),
                ..Default::default()
            });
        }
        Some(Piece::More)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{Seat, heard};
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn a_prepared_reply_requires_the_same_verified_buffer_before_delivery() {
        for (id, count, nonempty, ok) in [
            (7, 1, true, true),
            (7, 3, true, true),
            (7, 3, false, false),
            (7, 2, true, false),
            (7, 0, false, false),
            (8, 1, true, false),
        ] {
            let equal = matches!(count, 1 | 3);
            let mut seat = Seat::default();
            seat.desktop = Some(Arc::new(world::Desktop {
                generation: 1,
                focused: Some(id),
                field: Some(world::FocusedField {
                    surface: id,
                    window: Some(id),
                    nonempty: Some(nonempty),
                    ..Default::default()
                }),
                ..Default::default()
            }));
            let typed = seat::Typed {
                generation: 1,
                serial: 3,
                nonempty: true,
                field: seat::FieldRef {
                    surface: 7,
                    protected: false,
                },
            };
            let mut draft = Draft::new(typed, "An observed result");
            draft.window = Some(7);
            draft.whole = nonempty;
            for _ in 0..16 {
                seat.script.push_back(Some(SeatReply::Done(Done {
                    count,
                    ..Done::refused(if equal {
                        Outcome::Verified
                    } else {
                        Outcome::Unverified
                    })
                })));
            }
            assert_eq!(
                draft.recheck(&mut seat).await.is_ok(),
                ok,
                "window {id} count {count} nonempty {nonempty}"
            );
            assert_eq!(seat.inputs, 0);
            assert_eq!(draft.typed, typed);
        }
    }

    /// What the person meant decides, not the exact words. Without the
    /// decision engine (as here) the local rule decides. Each piece is
    /// (words, seconds of silence before it).
    #[tokio::test(start_paused = true)]
    async fn literal_writing_ends_when_the_person_means_it() {
        #[derive(Debug)]
        enum End {
            Insert(&'static str),
            Cancelled,
            Stopped,
        }
        use End::*;
        const Q: f64 = 0.2; // a recogniser's split inside one breath
        const P: f64 = 1.5; // a pause: the utterance stands alone
        for (parts, expected) in [
            // The name, heard as its own piece just before the control,
            // goes with it however it was misheard.
            (
                &[("Ghosts", Q), ("Stop dictating.", Q)][..],
                Insert("Hello."),
            ),
            (&[("Goes.", Q), ("End dictation.", Q)], Insert("Hello.")),
            (&[("Coast.", Q), ("Done dictating.", Q)], Insert("Hello.")),
            (&[("Good.", Q), ("Stop dictating.", Q)], Insert("Hello.")),
            (&[("Go.", Q), ("Stop dictating.", Q)], Insert("Hello.")),
            // After a pause a short word is the person's own text.
            (
                &[("Good.", Q), ("Stop dictating.", P)],
                Insert("Hello. Good."),
            ),
            (&[("Go.", Q), ("Stop dictating.", P)], Insert("Hello. Go.")),
            // The name is evidence, never a requirement.
            (&[("Go stop dictating.", P)], Insert("Hello.")),
            (&[("Coast, done dictating!", Q)], Insert("Hello.")),
            (&[("Ghosts stop dictating.", Q)], Insert("Hello.")),
            (&[("Ghosts. Stop dictating.", Q)], Insert("Hello.")),
            (&[("Stop dictating.", Q)], Insert("Hello.")),
            (&[("That's all!", Q)], Insert("Hello.")),
            (&[("Hey Ghost, that’s all.", Q)], Insert("Hello.")),
            (&[("Okay, that's all.", P)], Insert("Hello.")),
            (
                &[("Okay. Ghost, stop dictating.", Q)],
                Insert("Hello. Okay."),
            ),
            (
                &[("Text with café. Ghost, stop dictating.", Q)],
                Insert("Hello. Text with café."),
            ),
            (
                &[("One last word — done dictating.", Q)],
                Insert("Hello. One last word"),
            ),
            // Mentions, quotations and continuations are text.
            (
                &[
                    ("I told him to stop dictating terms.", Q),
                    ("End dictation.", P),
                ],
                Insert("Hello. I told him to stop dictating terms."),
            ),
            (
                &[("I told him to stop dictating.", Q), ("End dictation.", P)],
                Insert("Hello. I told him to stop dictating."),
            ),
            (
                &[
                    ("Ghosts", Q),
                    ("are stories.", Q),
                    ("Ghost, stop dictating.", P),
                ],
                Insert("Hello. Ghosts are stories."),
            ),
            (
                &[("He said, “stop dictating.”", Q), ("Done dictating.", P)],
                Insert("Hello. He said, “stop dictating.”"),
            ),
            // A request is text in literal dictation.
            (
                &[("Stop.", Q), ("Send it.", P), ("Ghost, stop dictating.", P)],
                Insert("Hello. Stop. Send it."),
            ),
            // The local rule alone cannot read a badly misheard Stop, and
            // literal dictation is a private recording the engine never
            // hears (ADR 0082 as amended). It is written as text.
            (
                &[("Stapen!", P), ("Stop dictating.", P)],
                Insert("Hello. Stapen!"),
            ),
            // A lone Stop after a pause is the local Stop.
            (&[("Stop.", P)], Stopped),
            (&[("Ghost, stop.", Q)], Stopped),
            (&[("Cancel dictation.", Q)], Cancelled),
            (&[("Hey Ghost, cancel dictation.", Q)], Cancelled),
        ] {
            let mut desk = Desk::new(None);
            let mut seat = Seat::default();
            let mut recording = None;
            let mut result = desk
                .capture(&mut seat, &mut recording, &heard("Write this: Hello."))
                .await;
            for (words, pause) in parts {
                assert!(matches!(result, Some(Piece::More)), "{parts:?}");
                tokio::time::advance(Duration::from_secs_f64(*pause)).await;
                result = desk.capture(&mut seat, &mut recording, &heard(words)).await;
            }
            match (&expected, result) {
                (Insert(text), Some(Piece::Insert(Task::Type(payload)))) => {
                    assert_eq!(payload.0, *text, "{parts:?}")
                }
                (Cancelled, Some(Piece::End(_))) => assert_eq!(seat.cancels, 1, "{parts:?}"),
                (Stopped, Some(Piece::Stop)) => (),
                _ => panic!("{parts:?}: expected {expected:?}"),
            }
            assert!(recording.is_none(), "{parts:?}");
            assert_eq!(seat.inputs, 0, "{parts:?}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn losing_the_window_or_one_piece_refuses_the_whole_insert() {
        for (window, surface, tail) in [
            (Some(2), 1, "First."),
            (Some(1), 2, "A different field."),
            (None, 1, "First."),
            (Some(1), 1, "An invalid\0piece."),
            (Some(1), 1, &"é".repeat(2_000)),
        ] {
            let mut desk = Desk::new(None);
            let mut seat = Seat::default();
            let mut recording = Some(Dictation {
                window: window.map(|id| {
                    (
                        id,
                        seat::FieldRef {
                            surface,
                            protected: false,
                        },
                    )
                }),
                text: seat::literal("The prior sentence."),
                last: 0,
                ended: None,
            });
            for words in [tail, "Click Submit."] {
                assert!(
                    matches!(
                        desk.capture(&mut seat, &mut recording, &heard(words)).await,
                        Some(Piece::More)
                    ),
                    "window={window:?}, field={surface}, {} bytes",
                    words.len()
                );
            }
            let result = desk
                .capture(&mut seat, &mut recording, &heard("Ghost, stop dictating."))
                .await;
            assert!(
                matches!(result, Some(Piece::End(_))),
                "window={window:?}, field={surface}, {} bytes",
                tail.len()
            );
            assert!(recording.is_none());
            assert!(seat.presses.lock().unwrap().is_empty());
        }
    }
}
