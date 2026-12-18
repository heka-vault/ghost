//! Live text: the person's words appear in the focused field as they speak
//! (docs/design/ghost-north-star.md, "Three kinds of speech"). The words
//! still settling are shown inline as provisional text, the way an input
//! method shows what it is composing (text-input v3 pre-edit), and are
//! replaced as they firm up; each settled stretch is committed once.
//!
//! The coordinator decides when a passage starts, which field it goes to
//! and when it ends; the seat owns what is provisional and what is
//! committed. Words are data only: they never become a command, and no
//! word reaches a log, the journal or the event bus (`TypedText` redacts
//! itself in `Debug`).

use serde::{Deserialize, Serialize};

use super::{FieldRef, Typed, TypedText};

/// One step of a live-text passage (`seat::Request::Compose`).
#[derive(Debug, Serialize, Deserialize)]
pub enum Compose {
    /// Start a passage in this field: the focused field's identity from the
    /// model (`world::Desktop::field`) or a `Typed` receipt. Refused, with
    /// nothing shown, when it is not the keyboard destination, is protected,
    /// or takes no text. Answers `Reply::Composed`.
    Begin(FieldRef),
    /// The recogniser's words for this passage so far, whole each time
    /// (later revisions replace earlier ones). The seat cleans them (fillers,
    /// repeats, false starts, spoken corrections, capitals), shows what may
    /// still change as provisional text and commits what has settled.
    Heard(Heard),
    /// Low level: in one step, remove `replace` characters this passage
    /// committed (where the app allows it), commit `commit`, then show
    /// `provisional` (empty clears it).
    Show {
        replace: u32,
        commit: TypedText,
        provisional: TypedText,
    },
    /// Commit what is shown (cleaned) and end the passage.
    Finish,
    /// Drop the provisional text, keep what was committed, end the passage.
    /// Stop does the same, at the compositor, before anything else.
    Cancel,
}

/// The passage's words as heard so far.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Heard {
    /// Words two reads agreed on (`PartialWords::stable`, across every
    /// segment of the passage so far), space-separated.
    pub stable: TypedText,
    /// The newest read's words after them; they may still change.
    pub tail: TypedText,
    /// The person paused (a segment's final read): everything heard is
    /// settled and may be committed.
    pub pause: bool,
}

/// Where a passage stands after a step. Counts and identities only.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Composed {
    /// The field the passage is bound to.
    pub field: Option<FieldRef>,
    /// The compositor's token for this field's text input: a new focus,
    /// even within the same surface, is a new token.
    pub token: u64,
    /// Characters committed into the field by this passage.
    pub committed: u32,
    /// Characters shown as provisional text now. When focus moved
    /// (`moved`): what was provisional then, which an application may have
    /// kept as text (Chromium and Electron confirm a composition on blur).
    pub provisional: u32,
    /// Provisional text is shown inline in this field. False where the
    /// field cannot show it (an X client): settled stretches are committed
    /// directly and nothing is provisional.
    pub inline: bool,
    /// The field may replace text it already took (it reports surrounding
    /// text); otherwise a correction of committed text uses Backspace.
    pub replaces: bool,
    /// The passage is over (finished, cancelled, or the field went away).
    pub ended: bool,
    /// Focus left the field mid-passage: nothing more was composed there.
    pub moved: bool,
    /// Monotonic ns the last change reached the seat; zero if none.
    pub input_ns: u64,
    /// A correction of committed text could not be confirmed (the editor
    /// showed neither its text nor a commit after the deletion): nothing
    /// more was committed and the passage ended. The field may hold less
    /// than the passage; show the person.
    #[serde(default)]
    pub unconfirmed: bool,
    /// On a successful `Finish` that committed text: the same receipt a
    /// verified `Request::Type` returns (field, its text-input serial, the
    /// compositor generation, nonempty), for a later `ClickIf`. None when
    /// nothing was committed, on `Cancel`, and when focus moved.
    #[serde(default)]
    pub typed: Option<Typed>,
}

/// Words at the end of what has settled that stay provisional until the
/// sentence ends or the person pauses: a spoken correction ("Thursday,
/// actually Friday"), a false start or a repeat reaches back this far, and
/// committed text cannot be silently rewritten in every app.
pub const HOLD_WORDS: usize = 4;

/// One change to the field: remove `replace` characters (`replace_bytes`
/// bytes) this passage committed, commit `commit`, show `provisional`.
#[derive(PartialEq, Eq)]
pub struct Step {
    pub replace: usize,
    pub replace_bytes: usize,
    pub commit: zeroize::Zeroizing<String>,
    pub provisional: zeroize::Zeroizing<String>,
}

impl std::fmt::Debug for Step {
    // Counts only, never the words.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Step")
            .field("replace", &self.replace)
            .field("commit", &self.commit.chars().count())
            .field("provisional", &self.provisional.chars().count())
            .finish()
    }
}

/// What a passage has put in the field: pure, so the policy is tested
/// without a compositor. The seat applies each `Step` and then `applied`.
#[derive(Default)]
pub struct Composer {
    committed: zeroize::Zeroizing<String>,
    shown: zeroize::Zeroizing<String>,
    /// Put before the passage's first word: a space when the field already
    /// holds text.
    lead: &'static str,
    /// The field shows provisional text (a Wayland editor); otherwise only
    /// settled text is committed.
    pub inline: bool,
}

impl Composer {
    pub fn new(inline: bool, after_text: bool) -> Self {
        Self {
            inline,
            lead: if after_text { " " } else { "" },
            ..Self::default()
        }
    }

    pub fn committed(&self) -> &str {
        &self.committed
    }

    pub fn shown(&self) -> &str {
        &self.shown
    }

    /// The step for the words heard so far, or None when the field already
    /// shows them.
    pub fn heard(&self, heard: &Heard) -> Option<Step> {
        let settle = if heard.pause {
            Settle::Pause
        } else {
            Settle::Stable
        };
        let (target, settled) = self.target(heard, settle);
        self.plan(&target, settled)
    }

    /// Everything heard committed, nothing provisional.
    pub fn finish(&self, heard: Option<&Heard>) -> Option<Step> {
        let (target, len) = match heard {
            Some(h) => self.target(h, Settle::All),
            None => {
                let mut all = zeroize::Zeroizing::new(String::new());
                all.push_str(&self.committed);
                all.push_str(&self.shown);
                let n = all.len();
                (all, n)
            }
        };
        self.plan(&target, len)
    }

    /// The seat took the step.
    pub fn applied(&mut self, step: &Step) {
        let keep = self.committed.len() - step.replace_bytes;
        self.committed.truncate(keep);
        self.committed.push_str(&step.commit);
        self.shown.clear();
        self.shown.push_str(&step.provisional);
    }

    /// The cleaned passage, and how much of it has settled.
    fn target(&self, heard: &Heard, settle: Settle) -> (zeroize::Zeroizing<String>, usize) {
        use ghost_desktop_core::cleanup::live;
        let mut words = zeroize::Zeroizing::new(String::with_capacity(
            heard.stable.0.len() + heard.tail.0.len() + 1,
        ));
        words.push_str(&heard.stable.0);
        words.push(' ');
        words.push_str(&heard.tail.0);
        let cleaned = live(&words);
        let mut target = zeroize::Zeroizing::new(String::with_capacity(cleaned.len() + 1));
        if !cleaned.is_empty() {
            target.push_str(self.lead);
            target.push_str(&cleaned);
        }
        match settle {
            Settle::All => {
                let n = target.len();
                return (target, n);
            }
            // At a pause everything is settled but the last word and its
            // punctuation: the next words may still join it ("noon." then
            // "to review" makes "noon to review") or correct it ("Thursday."
            // then "actually Friday"), and committed text cannot be changed
            // in every application (`seat::correct`). Finish commits it.
            Settle::Pause => {
                let n = word_floor(&target, target.len());
                return (target, n);
            }
            Settle::Stable => {}
        }
        let stable = live(&heard.stable.0);
        let mut settled_text = zeroize::Zeroizing::new(String::with_capacity(stable.len() + 1));
        if !stable.is_empty() {
            settled_text.push_str(self.lead);
            settled_text.push_str(&stable);
        }
        let settled = settled_point(&target, &settled_text);
        (target, settled)
    }

    fn plan(&self, target: &str, settled: usize) -> Option<Step> {
        let committed: &str = &self.committed;
        // Committed text stays unless the passage now says otherwise.
        let (base, settled) = if target.starts_with(committed) {
            (committed.len(), settled.max(committed.len()))
        } else {
            (common_words(committed, target), settled)
        };
        let base = base.min(settled.max(word_floor(target, settled)));
        let settled = settled.max(base);
        let replace_bytes = committed.len() - base.min(committed.len());
        let commit = &target[base..settled];
        let provisional = if self.inline { &target[settled..] } else { "" };
        let step = Step {
            replace: committed[committed.len() - replace_bytes..].chars().count(),
            replace_bytes,
            commit: zeroize::Zeroizing::new(commit.to_owned()),
            provisional: zeroize::Zeroizing::new(provisional.to_owned()),
        };
        let nothing =
            step.replace == 0 && step.commit.is_empty() && *step.provisional == *self.shown;
        (!nothing).then_some(step)
    }
}

/// How much of a passage a step may commit.
#[derive(Clone, Copy)]
enum Settle {
    /// What the stable words share, less the last `HOLD_WORDS`.
    Stable,
    /// A pause: all but the last word.
    Pause,
    /// Finish: everything.
    All,
}

/// The last word boundary at or before `at`.
fn word_floor(text: &str, at: usize) -> usize {
    text[..at].rfind(' ').unwrap_or(0)
}

/// The longest prefix of both that ends at a word's end in each.
fn common_words(a: &str, b: &str) -> usize {
    let mut end = 0;
    let mut last_word = 0;
    for ((i, x), y) in a.char_indices().zip(b.chars()) {
        if x != y {
            break;
        }
        end = i + x.len_utf8();
        if x == ' ' {
            last_word = i;
        }
    }
    let whole = |s: &str| end == s.len() || s[end..].starts_with(' ');
    if whole(a) && whole(b) { end } else { last_word }
}

/// How much of `target` has settled: the part the cleaned stable words
/// share with it, less its last `HOLD_WORDS` words. The recogniser's
/// punctuation at the edge of what is stable is still a guess (a partial
/// read "Thursday. Actually Friday" that the final read "Thursday, actually
/// Friday"), so a sentence's end does not settle it. Always at a word's end
/// (the provisional text starts with its space).
pub fn settled_point(target: &str, stable: &str) -> usize {
    let shared = common_words(stable, target);
    let head = &target[..shared];
    let ends: Vec<usize> = head
        .match_indices(' ')
        .map(|(i, _)| i)
        .filter(|&i| i > 0 && !head[..i].ends_with(' '))
        .chain((shared > 0).then_some(shared))
        .collect();
    if ends.len() > HOLD_WORDS {
        ends[ends.len() - 1 - HOLD_WORDS]
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heard(stable: &str, tail: &str, pause: bool) -> Heard {
        Heard {
            stable: TypedText(stable.into()),
            tail: TypedText(tail.into()),
            pause,
        }
    }

    /// A passage of revisions as partial words publish them, then the
    /// field's text: (committed, provisional) after each.
    #[test]
    fn a_passage_grows_live_and_ends_exact() {
        let revisions: &[(&str, &str, bool, &str, &str)] = &[
            ("", "Um, let's", false, "", "Let's"),
            ("Um, let's", "meet on", false, "", "Let's meet on"),
            (
                "Um, let's meet on",
                "Thursday,",
                false,
                "",
                "Let's meet on Thursday,",
            ),
            (
                "Um, let's meet on Thursday,",
                "actually Friday",
                false,
                "",
                "Let's meet on Friday",
            ),
            (
                "Um, let's meet on Thursday, actually Friday at",
                "noon.",
                false,
                "Let's",
                " meet on Friday at noon.",
            ),
            (
                "Um, let's meet on Thursday, actually Friday at noon.",
                "",
                false,
                "Let's meet",
                " on Friday at noon.",
            ),
            (
                "Um, let's meet on Thursday, actually Friday at noon. Bring the the",
                "slides",
                false,
                "Let's meet on Friday",
                " at noon. Bring the slides",
            ),
            (
                "Um, let's meet on Thursday, actually Friday at noon. Bring the the slides.",
                "",
                true,
                "Let's meet on Friday at noon. Bring the",
                " slides.",
            ),
        ];
        let mut c = Composer::new(true, false);
        for (stable, tail, pause, committed, shown) in revisions {
            let h = heard(stable, tail, *pause);
            if let Some(step) = c.heard(&h) {
                assert_eq!(
                    step.replace, 0,
                    "never rewrites committed text: {stable:?} {tail:?}"
                );
                c.applied(&step);
            }
            assert_eq!(
                (c.committed(), c.shown()),
                (*committed, *shown),
                "after {stable:?} + {tail:?}"
            );
        }
        // A pause keeps the last word provisional; Finish commits it.
        let step = c.finish(None).expect("the last word");
        assert_eq!((step.replace, step.commit.as_str()), (0, " slides."));
        c.applied(&step);
        assert_eq!(
            (c.committed(), c.shown()),
            ("Let's meet on Friday at noon. Bring the slides.", "")
        );
    }

    #[test]
    fn settled_point_holds_back_the_last_words() {
        let table: &[(&str, &str, &str)] = &[
            // (target, cleaned stable, committed part)
            ("One two three", "One two three", ""),
            (
                "One two three four five six",
                "One two three four five six",
                "One two",
            ),
            ("Done. One two", "Done. One two", ""),
            (
                "Done. One two three four five six",
                "Done. One two three four",
                "Done.",
            ),
            (
                "Let's meet on Thursday. Actually",
                "Let's meet on Thursday. Actually",
                "Let's",
            ),
            ("Done thing", "Different", ""),
            (
                " Lead one two three four five",
                " Lead one two three four five",
                " Lead one",
            ),
        ];
        for (target, stable, want) in table {
            let at = settled_point(target, stable);
            assert_eq!(&target[..at], *want, "{target:?} / {stable:?}");
        }
    }

    #[test]
    fn a_correction_after_a_pause_happens_in_the_pre_edit() {
        let mut c = Composer::new(true, false);
        let step = c.heard(&heard("Send it to Bob.", "", true)).unwrap();
        c.applied(&step);
        assert_eq!((c.committed(), c.shown()), ("Send it to", " Bob."));
        let step = c
            .heard(&heard("Send it to Bob, sorry, Alice.", "", true))
            .unwrap();
        assert_eq!(step.replace, 0, "{step:?}");
        c.applied(&step);
        assert_eq!((c.committed(), c.shown()), ("Send it to", " Alice."));
        // The rig's passage: the period after a pause joins the next words.
        let mut c = Composer::new(true, true);
        let step = c.heard(&heard("Meet Alex at noon.", "", true)).unwrap();
        c.applied(&step);
        let step = c
            .heard(&heard(
                "Meet Alex at noon to review the release checklist.",
                "",
                true,
            ))
            .unwrap();
        assert_eq!(step.replace, 0, "{step:?}");
        c.applied(&step);
        let step = c.finish(None).unwrap();
        c.applied(&step);
        assert_eq!(
            c.committed(),
            " Meet Alex at noon to review the release checklist."
        );
    }

    #[test]
    fn a_correction_into_committed_text_replaces_it() {
        let mut c = Composer::new(true, false);
        let step = c.finish(Some(&heard("Send it to Bob.", "", true))).unwrap();
        c.applied(&step);
        assert_eq!(c.committed(), "Send it to Bob.");
        let step = c
            .heard(&heard("Send it to Bob, sorry, Alice.", "", true))
            .unwrap();
        assert_eq!(step.replace, " Bob.".len(), "{step:?}");
        c.applied(&step);
        assert_eq!((c.committed(), c.shown()), ("Send it to", " Alice."));
    }

    #[test]
    fn without_inline_text_only_settled_words_are_committed() {
        let mut c = Composer::new(false, true);
        let words = "We can ship the release on Friday morning";
        let step = c.heard(&heard(words, "after", false)).unwrap();
        c.applied(&step);
        assert_eq!(c.shown(), "");
        assert_eq!(c.committed(), " We can ship the");
        let step = c
            .finish(Some(&heard(words, "after lunch.", false)))
            .unwrap();
        c.applied(&step);
        assert_eq!(
            c.committed(),
            " We can ship the release on Friday morning after lunch."
        );
    }

    #[test]
    fn finish_commits_what_is_shown_and_cancel_state_is_untouched() {
        let mut c = Composer::new(true, false);
        let step = c.heard(&heard("", "Hello there", false)).unwrap();
        c.applied(&step);
        assert_eq!((c.committed(), c.shown()), ("", "Hello there"));
        let step = c.finish(None).unwrap();
        assert_eq!(&*step.commit, "Hello there");
        assert!(step.provisional.is_empty());
        c.applied(&step);
        assert_eq!((c.committed(), c.shown()), ("Hello there", ""));
    }

    #[test]
    fn steps_and_heard_text_never_show_words_in_debug() {
        let h = heard("secret words", "more secret", false);
        let step = Composer::new(true, false).heard(&h).unwrap();
        let shown = format!("{h:?} {step:?}");
        assert!(!shown.contains("secret"), "{shown}");
    }
}

/// The recorded passage (`ghost-voice` example `live-text-probe`: Kokoro
/// speech read by the real Parakeet stage in real time) through the
/// composer: committed text is never taken back, the field grows in many
/// steps, and it ends exactly as the whole passage cleaned.
#[cfg(test)]
mod recorded {
    use super::*;

    #[test]
    fn the_recorded_passage_never_rewrites_committed_text() {
        let v: serde_json::Value =
            serde_json::from_str(include_str!("live_text_passage.json")).unwrap();
        let words = |a: &serde_json::Value| {
            a.as_array()
                .unwrap()
                .iter()
                .map(|w| w.as_str().unwrap())
                .collect::<Vec<_>>()
                .join(" ")
        };
        let mut c = Composer::new(true, false);
        let mut done = String::new();
        let mut finals = Vec::new();
        let mut steps = 0;
        for e in v["events"].as_array().unwrap() {
            let (stable, tail) = (words(&e["stable"]), words(&e["uncertain"]));
            let last = e["final"].as_bool().unwrap();
            let h = if last {
                finals.push(stable.clone());
                done = finals.join(" ");
                Heard {
                    stable: TypedText(done.clone()),
                    tail: TypedText::default(),
                    pause: true,
                }
            } else {
                let joined = [done.as_str(), stable.as_str()]
                    .iter()
                    .filter(|s| !s.is_empty())
                    .copied()
                    .collect::<Vec<_>>()
                    .join(" ");
                Heard {
                    stable: TypedText(joined),
                    tail: TypedText(tail),
                    pause: false,
                }
            };
            if let Some(step) = c.heard(&h) {
                assert_eq!(step.replace, 0, "committed text taken back at t={}", e["t"]);
                c.applied(&step);
                steps += 1;
            }
        }
        if let Some(step) = c.finish(None) {
            assert_eq!(step.replace, 0);
            c.applied(&step);
        }
        let want = ghost_desktop_core::cleanup::live(&finals.join(" "));
        assert_eq!(c.committed(), want.as_str());
        assert_eq!(c.shown(), "");
        assert_eq!(
            c.committed(),
            "Let's meet on Friday at noon. Bring the release notes and the test results. \
             We can review the checklist together after lunch."
        );
        assert!(steps >= 8, "{steps} visible steps");
    }
}
