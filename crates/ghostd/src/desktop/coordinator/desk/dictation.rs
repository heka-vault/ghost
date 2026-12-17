//! A speech endpoint finishes a piece of text, never a command. Own the
//! literal until a local finish or cancel at a speech boundary. No clock or model
//! can turn a continuation into a request.
use super::*;

pub(super) struct Dictation {
    window: Option<(u64, seat::FieldRef)>,
    text: Option<seat::TypedText>,
    last: usize,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ending {
    Finish,
    Cancel,
}

const FINISH: &[&str] = &[
    "stop dictating",
    "done dictating",
    "end dictation",
    "that s all",
    "thats all",
];

/// The same matcher and tolerance Ghost Voice uses to split a wake from
/// its request. A loose name shape counts only immediately before an
/// actual dictation control, never as a replacement inside the text.
fn addressed_request(words: &str) -> Option<String> {
    use ghost_infer::wake::{
        detector::{ADDRESS_PHRASE, REMAINDER_FUZZY},
        match_opening,
    };
    if let Some(found) = match_opening(words, ADDRESS_PHRASE, REMAINDER_FUZZY, &[] as &[&str]) {
        return Some(found.remainder);
    }
    // Unlike wake detection, dictation has no acoustic hit to support a
    // loose name shape. Require its final consonants too, so a last word
    // like “Good” or “Go” doesn't disappear when the person finishes.
    let found = match_opening(words, ADDRESS_PHRASE, REMAINDER_FUZZY, FINISH)?;
    let address = words.strip_suffix(&found.remainder)?.trim_end();
    address.ends_with("st").then_some(found.remainder)
}

fn command(words: &str) -> Option<Ending> {
    if words.len() > 96
        || words.trim().starts_with(['"', '“', '‘', '\''])
        || words.trim().ends_with(['"', '”', '’', '\''])
    {
        return None;
    }
    let plain = normal(words);
    if FINISH.contains(&plain.as_str()) {
        return Some(Ending::Finish);
    }
    if plain == "cancel dictation" {
        return Some(Ending::Cancel);
    }
    if plain.split_whitespace().count() > 5 {
        return None;
    }
    let request = addressed_request(&plain)?;
    if FINISH.contains(&request.as_str()) {
        Some(Ending::Finish)
    } else if matches!(request.as_str(), "stop" | "cancel dictation") {
        Some(Ending::Cancel)
    } else {
        None
    }
}

fn name_only(words: &str) -> bool {
    let last = normal(words);
    !last.is_empty()
        && last.split_whitespace().count() <= 2
        && addressed_request(&format!("{last} stop dictating")).as_deref() == Some("stop dictating")
}

/// A whole control utterance or a suffix after a speech pause. Preserve
/// the original payload, including sentence punctuation and Unicode.
fn ending(words: &str) -> Option<(&str, Ending)> {
    // A sentence before the control is payload, even if it starts
    // with one of the interjections accepted by the wake matcher.
    if !words
        .trim_end_matches(['.', '!', '?', '…', ' '])
        .contains(['.', '!', '?', '…', '\n'])
        && let Some(end) = command(words)
    {
        return Some(("", end));
    }
    for (i, c) in words
        .char_indices()
        .filter(|(_, c)| ".!?…—–,;:\n".contains(*c))
    {
        let after = &words[i + c.len_utf8()..];
        if !after.starts_with(char::is_whitespace) && !"…—–\n".contains(c) {
            continue;
        }
        if let Some(end) = command(after) {
            let cut = if ".!?…".contains(c) {
                i + c.len_utf8()
            } else {
                i
            };
            let payload = words[..cut].trim_end();
            return Some((if name_only(payload) { "" } else { payload }, end));
        }
    }
    None
}

pub(super) fn finish(words: &str) -> bool {
    matches!(ending(words), Some((_, Ending::Finish)))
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

    fn hear(&mut self, piece: &str, opening: bool) -> Option<Ending> {
        let Some((prefix, end)) =
            ending(piece).filter(|(before, _)| !opening || !before.is_empty())
        else {
            self.append(piece);
            return None;
        };
        if prefix.is_empty()
            && end == Ending::Finish
            && let Some(text) = &mut self.text
            && name_only(&text.0[self.last..])
        {
            text.0.truncate(self.last);
        }
        self.append(prefix);
        Some(end)
    }
}

#[cfg(test)]
pub(super) fn replay_insert(segments: &[&str]) -> Option<String> {
    let (first, rest) = segments.split_first()?;
    let mut d = Dictation {
        window: None,
        text: Some(seat::TypedText(String::new())),
        last: 0,
    };
    let mut end = d.hear(opening(first)?, true);
    for piece in rest {
        if end.is_some() {
            return None;
        }
        end = d.hear(piece, false);
    }
    (end == Some(Ending::Finish))
        .then(|| d.text.map(|t| t.0.clone()))
        .flatten()
}

pub(super) enum Piece {
    More,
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
                    });
                    return Some(Piece::End(line));
                }
            };
            *recording = Some(Dictation {
                window,
                text: Some(seat::TypedText(String::new())),
                last: 0,
            });
        }
        if let Some(end) = recording.as_mut()?.hear(piece, starting) {
            let recording = recording.take()?;
            self.bubbling = false;
            let _ = controls.seat(Request::Bubble(None)).await;
            if end == Ending::Cancel {
                controls.cancel();
                return Some(Piece::End("Dictation cancelled. I didn't type anything."));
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
        self.bubble(
            controls,
            if dictation.text.is_some() {
                piece
            } else {
                "Dictation too long or invalid"
            },
        )
        .await;
        if let Some(tx) = &self.traces {
            let _ = tx.send(Trace {
                kind: "dictating",
                endpoint_ns: mono(heard.endpoint),
                final_ns: mono(heard.recognized),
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

    #[tokio::test(start_paused = true)]
    async fn literal_endings_keep_every_word_until_the_final_control() {
        for (parts, expected) in [
            (&["Ghosts", "Stop dictating."][..], Some("Hello.")),
            (&["Goes.", "End dictation."], Some("Hello.")),
            (&["Coast.", "Done dictating."], Some("Hello.")),
            (&["Good.", "Stop dictating."], Some("Hello. Good.")),
            (&["Go.", "Stop dictating."], Some("Hello. Go.")),
            (&["Okay. Ghost, stop dictating."], Some("Hello. Okay.")),
            (&["Coast, done dictating!"], Some("Hello.")),
            (&["Ghosts stop dictating."], Some("Hello.")),
            (&["Ghosts. Stop dictating."], Some("Hello.")),
            (&["Stop dictating."], Some("Hello.")),
            (&["That's all!"], Some("Hello.")),
            (&["Hey Ghost, that’s all."], Some("Hello.")),
            (
                &["Text with café. Ghost, stop dictating."],
                Some("Hello. Text with café."),
            ),
            (
                &["One last word — done dictating."],
                Some("Hello. One last word"),
            ),
            (
                &["I told him to stop dictating terms.", "End dictation."],
                Some("Hello. I told him to stop dictating terms."),
            ),
            (
                &["I told him to stop dictating.", "End dictation."],
                Some("Hello. I told him to stop dictating."),
            ),
            (
                &["Ghosts", "are stories.", "Ghost, stop dictating."],
                Some("Hello. Ghosts are stories."),
            ),
            (
                &["He said, “stop dictating.”", "Done dictating."],
                Some("Hello. He said, “stop dictating.”"),
            ),
            (
                &["Stop.", "Send it.", "Ghost, stop dictating."],
                Some("Hello. Stop. Send it."),
            ),
            (&["Ghost, stop."], None),
            (&["Cancel dictation."], None),
            (&["Hey Ghost, cancel dictation."], None),
        ] {
            let mut desk = Desk::new(None);
            let mut seat = Seat::default();
            let mut recording = None;
            let mut result = desk
                .capture(&mut seat, &mut recording, &heard("Write this: Hello."))
                .await;
            for words in parts {
                assert!(matches!(result, Some(Piece::More)), "{parts:?}");
                result = desk.capture(&mut seat, &mut recording, &heard(words)).await;
            }
            match (expected, result) {
                (Some(text), Some(Piece::Insert(Task::Type(payload)))) => {
                    assert_eq!(payload.0, text, "{parts:?}")
                }
                (None, Some(Piece::End(_))) => assert_eq!(seat.cancels, 1, "{parts:?}"),
                _ => panic!("unexpected end state for {parts:?}"),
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
