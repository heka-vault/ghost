//! Taking back text a live-text passage already committed, so a correction
//! ("Thursday, actually Friday") reaches text the field has taken. Rare: the
//! composer keeps the last words provisional, at a pause the last word too
//! (`seat::Composer`), so most corrections happen in the pre-edit.
//!
//! A text-input `done` and a key are different protocol objects, and an
//! application may apply them in another order than they were sent: GTK
//! applies a `done` (a commit) as soon as it reads it but queues keys. So a
//! replacement committed right after Backspaces landed before them and left
//! the old tail and the new one together (rig run 20261217T051116Z: "noon
//! noon to review the release check"). Here nothing is committed after a
//! deletion until the deletion is seen to have taken effect, by what the
//! compositor can observe, and the mechanism follows what the editor does:
//!
//! - It reports surrounding text, and its report ends with the passage: the
//!   deletion goes by surrounding text in a `done` of its own, and counts as
//!   taken only when a report made after it ends with the kept text (COMPOSE
//!   CHECK, compared in the compositor; the text never leaves it).
//! - It reports none: Backspace, counted only when the editor commits its
//!   text-input state after the keys (a caret it reports).
//! - Anything else is not confirmed: nothing more is committed, the passage
//!   ends, and the reply says so (`Composed::unconfirmed`).
//!
//! Chromium answers each `done` with its text as it was before that `done`
//! (PROOF, 17 December), so a deletion is followed by one `done` that changes
//! nothing, and only a report after it counts. An editor whose report still
//! shows the old text is not taken to have ignored the deletion, and no
//! Backspace follows: before that refresh, Electron's own log showed "Send
//! it to" while its report said "Send it to Bob.", and a fallback deleted
//! twice.

use crate::desktop::pointer::Failure;

/// What the editor's last report says about the text before its cursor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seen {
    /// It reports no surrounding text.
    Unknown,
    /// The text before its cursor ends with the expected text.
    Matches,
    /// It does not.
    Differs,
}

/// One field as a correction sees it. `show` and `check` answer the
/// editor's text-input commit count as the compositor last saw it.
#[allow(async_fn_in_trait)]
pub trait Editor {
    async fn show(
        &mut self,
        replace_bytes: u32,
        commit: &str,
        provisional: &str,
    ) -> Result<u64, Failure>;
    async fn backspace(&mut self) -> Result<(), Failure>;
    async fn check(&mut self, expected: &str) -> Result<(Seen, u64), Failure>;
    async fn pause(&mut self, ms: u64);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Via {
    Surrounding,
    Backspace,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Corrected {
    /// The field holds the kept text, confirmed; commit after it.
    Done(Via),
    /// Not confirmed: commit nothing more.
    Unconfirmed,
}

/// How often the editor's report is read while waiting.
pub const POLL_MS: u64 = 10;
/// How long a report may take to show a cleared pre-edit or a deletion.
pub const REPORT_MS: u64 = 600;
/// How long Backspaces may take to be acknowledged.
pub const KEYS_MS: u64 = 1500;
/// The most committed characters a correction removes with Backspace.
pub const BACKSPACE_MOST: usize = 64;

/// Until the editor reports `expected` before its cursor in a report made
/// after `after` (when given), or the limit. The last answer.
async fn wait_for(
    ed: &mut impl Editor,
    expected: &str,
    after: Option<u64>,
    limit_ms: u64,
) -> Result<Seen, Failure> {
    let mut waited = 0;
    loop {
        let (seen, serial) = ed.check(expected).await?;
        let fresh = after.is_none_or(|a| serial > a);
        if seen == Seen::Unknown || (seen == Seen::Matches && fresh) || waited >= limit_ms {
            return Ok(if seen == Seen::Matches && !fresh {
                Seen::Differs
            } else {
                seen
            });
        }
        ed.pause(POLL_MS).await;
        waited += POLL_MS;
    }
}

/// Until the editor commits after `after`, or the limit.
async fn wait_commit(ed: &mut impl Editor, after: u64, limit_ms: u64) -> Result<bool, Failure> {
    let mut waited = 0;
    loop {
        let (_, serial) = ed.check("").await?;
        if serial > after {
            return Ok(true);
        }
        if waited >= limit_ms {
            return Ok(false);
        }
        ed.pause(POLL_MS).await;
        waited += POLL_MS;
    }
}

/// Take back `committed[keep..]`, leaving `committed[..keep]` and no
/// pre-edit. `Done` only when that is confirmed.
pub async fn take_back(
    ed: &mut impl Editor,
    committed: &str,
    keep: usize,
) -> Result<Corrected, Failure> {
    let kept = &committed[..keep];
    let removed = &committed[keep..];
    if removed.is_empty() {
        return Ok(Corrected::Done(Via::Surrounding));
    }
    ed.show(0, "", "").await?;
    // What the editor holds before anything is deleted.
    let before = wait_for(ed, committed, None, REPORT_MS).await?;
    match before {
        Seen::Matches if !kept.is_empty() => {
            let sent = ed.show(removed.len() as u32, "", "").await?;
            // One more `done` that changes nothing: Chrome reports its text
            // as it was before the latest `done`, so only this brings its
            // report past the deletion (PROOF, 17 December).
            ed.show(0, "", "").await?;
            Ok(
                if wait_for(ed, kept, Some(sent), REPORT_MS).await? == Seen::Matches {
                    Corrected::Done(Via::Surrounding)
                } else {
                    Corrected::Unconfirmed
                },
            )
        }
        // All of what it committed goes: nothing of the passage is left to
        // compare, so nothing would confirm it.
        Seen::Matches => Ok(Corrected::Unconfirmed),
        // The field no longer ends with what this passage committed (the
        // person edited it, the cursor moved, or its report is behind): touch
        // nothing.
        Seen::Differs => Ok(Corrected::Unconfirmed),
        Seen::Unknown => {
            let n = removed.chars().count();
            if n > BACKSPACE_MOST {
                return Ok(Corrected::Unconfirmed);
            }
            let (_, from) = ed.check("").await?;
            for _ in 0..n {
                ed.backspace().await?;
            }
            // No text to compare: the editor's own commit after the keys is
            // the only evidence they were applied.
            Ok(if wait_commit(ed, from, KEYS_MS).await? {
                Corrected::Done(Via::Backspace)
            } else {
                Corrected::Unconfirmed
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A field as applications treat input: a `done` is applied as soon as
    /// it is read (GTK), keys wait for the application's loop (`pause`).
    #[derive(Default)]
    struct Fake {
        text: String,
        preedit: String,
        keys: usize,
        serial: u64,
        /// Reports its surrounding text after each change.
        reports: bool,
        /// Answers every `done` with its text from before that `done`
        /// (Chromium).
        one_behind: bool,
        /// Ignores a deletion by surrounding text.
        ignores_delete: bool,
        /// Commits its text-input state after a key (a caret it reports).
        commits_on_keys: bool,
        reported: String,
        /// Every text the field held, for "never both".
        history: Vec<String>,
    }

    impl Fake {
        fn changed(&mut self, commits: bool, report: bool) {
            if commits {
                self.serial += 1;
            }
            if report {
                self.reported = self.text.clone();
            }
            self.history.push(self.text.clone());
        }
    }

    impl Editor for Fake {
        async fn show(
            &mut self,
            replace: u32,
            commit: &str,
            provisional: &str,
        ) -> Result<u64, Failure> {
            let sent = self.serial;
            let before = self.text.clone();
            let deleted = replace > 0 && !self.ignores_delete;
            if deleted {
                let keep = self.text.len().saturating_sub(replace as usize);
                self.text.truncate(keep);
            }
            self.text.push_str(commit);
            let changed = deleted
                || !commit.is_empty()
                || !self.preedit.is_empty()
                || !provisional.is_empty();
            self.preedit = provisional.to_owned();
            if self.one_behind {
                // Every `done` answered, with the text from before it.
                self.serial += 1;
                self.reported = before;
                self.history.push(self.text.clone());
            } else if changed || replace > 0 {
                self.changed(self.reports, self.reports);
            }
            Ok(sent)
        }
        async fn backspace(&mut self) -> Result<(), Failure> {
            self.keys += 1;
            Ok(())
        }
        async fn check(&mut self, expected: &str) -> Result<(Seen, u64), Failure> {
            if !self.reports || expected.is_empty() {
                return Ok((Seen::Unknown, self.serial));
            }
            let seen = if self.reported.ends_with(expected) {
                Seen::Matches
            } else {
                Seen::Differs
            };
            Ok((seen, self.serial))
        }
        async fn pause(&mut self, _ms: u64) {
            // The application's loop runs: queued keys apply.
            if self.keys > 0 {
                for _ in 0..self.keys {
                    self.text.pop();
                }
                self.keys = 0;
                self.changed(self.reports || self.commits_on_keys, self.reports);
            }
        }
    }

    /// The rig's correction, forced into committed text: " Meet Alex at
    /// noon." taken back to " Meet Alex at", then " noon to review the
    /// release checklist." committed only once that is confirmed.
    async fn noon(ed: &mut Fake) -> Corrected {
        ed.show(0, " Meet Alex at noon.", "").await.unwrap();
        let c = take_back(ed, " Meet Alex at noon.", " Meet Alex at".len())
            .await
            .unwrap();
        if c != Corrected::Unconfirmed {
            ed.show(0, " noon to review the release checklist.", "")
                .await
                .unwrap();
        }
        c
    }

    #[tokio::test]
    async fn a_correction_is_committed_only_after_the_deletion_shows() {
        let want = " Meet Alex at noon to review the release checklist.";
        // (editor, final text, result)
        let table: [(&str, Fake, &str, Corrected); 5] = [
            (
                "GTK: reports text, honours the deletion",
                Fake {
                    reports: true,
                    ..Fake::default()
                },
                want,
                Corrected::Done(Via::Surrounding),
            ),
            (
                "Chromium: answers each done with the text from before it",
                Fake {
                    reports: true,
                    one_behind: true,
                    ..Fake::default()
                },
                want,
                Corrected::Done(Via::Surrounding),
            ),
            (
                "an editor that reports text and ignores the deletion",
                Fake {
                    reports: true,
                    ignores_delete: true,
                    ..Fake::default()
                },
                " Meet Alex at noon.",
                Corrected::Unconfirmed,
            ),
            (
                "terminal: no text, commits a caret after keys",
                Fake {
                    commits_on_keys: true,
                    ..Fake::default()
                },
                want,
                Corrected::Done(Via::Backspace),
            ),
            (
                "silent: no text, no commit after keys",
                Fake::default(),
                " Meet Alex at",
                Corrected::Unconfirmed,
            ),
        ];
        for (name, mut ed, text, how) in table {
            let c = noon(&mut ed).await;
            // Keys still queued are applied by the application later.
            ed.pause(0).await;
            assert_eq!(c, how, "{name}");
            assert_eq!(ed.text, text, "{name}");
            assert!(
                !ed.history
                    .iter()
                    .any(|t| t.contains("noon noon") || t.contains("noon. noon")),
                "{name}: old and new together {:?}",
                ed.history
            );
            assert!(
                ed.history
                    .iter()
                    .all(|t| t.starts_with(" Meet Alex at") || t.is_empty()),
                "{name}: deleted past the correction {:?}",
                ed.history
            );
        }
    }

    #[tokio::test]
    async fn a_field_that_no_longer_ends_with_the_passage_is_left_alone() {
        let mut ed = Fake {
            reports: true,
            text: " Meet Alex at noon. Edited by hand".into(),
            reported: " Meet Alex at noon. Edited by hand".into(),
            ..Fake::default()
        };
        let c = take_back(&mut ed, " Meet Alex at noon.", 13).await.unwrap();
        assert_eq!(c, Corrected::Unconfirmed);
        assert_eq!(ed.text, " Meet Alex at noon. Edited by hand");
        assert_eq!(ed.keys, 0);
    }
}
