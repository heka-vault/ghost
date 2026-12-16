//! A speech endpoint finishes a piece of text, never a command. Own the
//! literal until a separate, addressed finish or cancel. No clock or model
//! can turn a continuation into a request.
use super::*;

pub(super) struct Dictation {
    window: Option<(u64, seat::FieldRef)>,
    text: Option<seat::TypedText>,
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
    words: Vec<[u8; 32]>,
    pub before: std::collections::HashSet<[u8; 32]>,
}

impl Draft {
    pub(super) fn new(typed: seat::Typed, text: &str) -> Self {
        Self {
            typed,
            words: normal(text).split_whitespace().map(fingerprint).collect(),
            before: Default::default(),
        }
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
    pub(super) fn bound(&self, view: &View, number: u64) -> bool {
        let Some((window, field)) = focused(view) else {
            return false;
        };
        let mut controls = view.controls.iter().filter(|c| c.number == number);
        self.typed.nonempty
            && self.typed.field == field
            && controls.next().is_some_and(|c| c.window == Some(window))
            && controls.next().is_none()
            && self.consistent(view, window, number)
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

pub(super) fn finish(words: &str) -> bool {
    matches!(
        normal(words).as_str(),
        "ghost stop dictating" | "hey ghost stop dictating"
    )
}

pub(super) enum Piece {
    More,
    Insert(Task),
    End(&'static str),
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
        if recording.is_none() {
            piece = opening(words)?;
            self.held = None;
            self.closing = None;
            self.confirmed = false;
            self.draft_until = None;
            self.readback = None;
            self.draft = None;
            let window = self.inspect(controls).await.as_ref().and_then(focused);
            *recording = Some(Dictation {
                window,
                text: Some(seat::TypedText(String::new())),
            });
        } else if finish(words)
            || matches!(
                normal(words).as_str(),
                "ghost cancel dictation" | "hey ghost cancel dictation"
            )
        {
            let recording = recording.take()?;
            self.bubbling = false;
            let _ = controls.seat(Request::Bubble(None)).await;
            if !finish(words) {
                return Some(Piece::End("Dictation cancelled. I didn't type anything."));
            }
            let Some(text) = recording.text.filter(|t| !t.0.trim().is_empty()) else {
                return Some(Piece::End(
                    "I couldn't use that dictation. I didn't type anything.",
                ));
            };
            let view = self.inspect(controls).await;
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
        // Do not type a prefix after an invalid or oversized segment, and
        // do not fall out of literal mode either.
        if !piece.trim().is_empty()
            && let Some(text) = &mut dictation.text
        {
            if let Some(next) = seat::literal(piece)
                && text.0.len() + usize::from(!text.0.is_empty()) + next.0.len() <= 4000
            {
                if !text.0.is_empty() {
                    text.0.push(' ');
                }
                text.0.push_str(&next.0);
            } else {
                dictation.text = None;
            }
        }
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
