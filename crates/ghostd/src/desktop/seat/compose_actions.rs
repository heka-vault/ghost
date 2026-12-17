//! Live text on the seat (`seat::Request::Compose`): the worker's half of a
//! passage. The words still settling are the field's pre-edit, replaced as
//! they firm up; each settled stretch is committed once, through the
//! compositor's COMPOSE operation (compositor/protocol.h), bound to the
//! field the passage began in by the compositor's token. Focus leaving the
//! field ends the passage there: nothing is ever composed into another
//! field, and nothing into a protected one. No word is logged.
use super::*;

use crate::desktop::seat::correct::{Corrected, Editor, Seen, take_back};
use crate::desktop::seat::{Compose, Composed, Composer, FieldRef, Heard, Step};

/// SURROUNDING_NONEMPTY in WORLD's field flags (compositor/protocol.h).
const FIELD_HOLDS_TEXT: u64 = 16;
/// Backspace (a Linux key code), for a correction of committed text in an
/// editor that cannot take it back by surrounding text.
const BACKSPACE: u16 = 14;

/// The passage's field as `correct::take_back` sees it: COMPOSE SHOW, CHECK
/// and a Backspace bound to the keyboard destination.
struct SeatEditor<'a> {
    client: &'a Mutex<Client>,
    generation: u64,
    surface: u64,
    token: u64,
    /// The editor's commit count when the last `done` was sent, and when.
    last_sent: &'a mut Option<(u64, Instant)>,
}

/// How long a new `done` waits for the editor to acknowledge the last one.
/// A `done` names the commit count the compositor has seen, and an editor
/// may discard one that is behind its own (foot dropped a Finish sent 3 ms
/// after a pre-edit, before its commit for that pre-edit had arrived).
const CAUGHT_UP_MS: u64 = 150;
/// How long the editor's commit count must hold still to count as caught up.
const QUIET_MS: u64 = 20;

impl Editor for SeatEditor<'_> {
    async fn show(
        &mut self,
        replace_bytes: u32,
        commit: &str,
        provisional: &str,
    ) -> Result<u64, Failure> {
        // Only a `done` close behind the last one can overtake the editor's
        // answer to it; partial words come about 400 ms apart.
        if let Some((sent, at)) = *self.last_sent
            && at.elapsed() < Duration::from_millis(CAUGHT_UP_MS)
        {
            // Until it has answered the last `done` and gone quiet (an editor
            // may commit more than once after one: a caret, then its text).
            let (mut waited, mut quiet, mut last) = (0, 0, 0);
            while waited < CAUGHT_UP_MS {
                let (_, serial) = self.check("").await?;
                if serial != last {
                    (last, quiet) = (serial, 0);
                } else if serial > sent && quiet >= QUIET_MS {
                    break;
                }
                self.pause(5).await;
                waited += 5;
                quiet += 5;
            }
        }
        let r = lock(self.client).compose_show(
            self.generation,
            self.surface,
            self.token,
            replace_bytes,
            commit,
            provisional,
        );
        debug(format_args!(
            "compose: show delete={replace_bytes} commit={} pre={} -> {r:?}",
            commit.len(),
            provisional.len()
        ));
        if let Ok(serial) = r {
            *self.last_sent = Some((serial, Instant::now()));
        }
        r
    }

    async fn backspace(&mut self) -> Result<(), Failure> {
        let mut client = lock(self.client);
        let w = client.world()?;
        if w.keyboard != self.surface || w.generation != self.generation {
            return Err(Failure::Changed);
        }
        client.chord_on(
            w.epoch,
            self.generation,
            w.focused_output,
            self.surface,
            BACKSPACE,
            0,
        )
    }

    async fn check(&mut self, expected: &str) -> Result<(Seen, u64), Failure> {
        let r =
            lock(self.client).compose_check(self.generation, self.surface, self.token, expected);
        debug(format_args!(
            "compose: check {} bytes -> {r:?}",
            expected.len()
        ));
        r
    }

    async fn pause(&mut self, ms: u64) {
        sleep(Duration::from_millis(ms)).await;
    }
}

pub(super) struct Passage {
    composer: Composer,
    field: FieldRef,
    token: u64,
    generation: u64,
    replaces: bool,
    serial: u64,
    /// The editor's commit count when the last `done` was sent, and when.
    last_sent: Option<(u64, Instant)>,
    input_ns: u64,
    last: Option<Heard>,
}

impl Passage {
    fn report(&self) -> Composed {
        Composed {
            field: Some(self.field),
            token: self.token,
            committed: self.composer.committed().chars().count() as u32,
            provisional: self.composer.shown().chars().count() as u32,
            inline: self.composer.inline,
            replaces: self.replaces,
            ended: false,
            moved: false,
            input_ns: self.input_ns,
            typed: None,
            unconfirmed: false,
        }
    }
}

fn ended(field: Option<FieldRef>, moved: bool) -> Composed {
    Composed {
        field,
        ended: true,
        moved,
        ..Composed::default()
    }
}

impl Desk {
    pub(super) async fn compose(&mut self, step: Compose) -> Composed {
        match step {
            Compose::Begin(field) => self.compose_begin(field).await,
            Compose::Heard(heard) => {
                let Some(p) = self.passage.as_mut() else {
                    return ended(None, false);
                };
                let step = p.composer.heard(&heard);
                p.last = Some(heard);
                match step {
                    Some(step) => self.compose_apply(step, false).await,
                    None => p.report(),
                }
            }
            Compose::Show {
                replace,
                commit,
                provisional,
            } => {
                let Some(p) = self.passage.as_ref() else {
                    return ended(None, false);
                };
                let committed = p.composer.committed();
                let replace = (replace as usize).min(committed.chars().count());
                let replace_bytes = committed
                    .char_indices()
                    .rev()
                    .nth(replace.wrapping_sub(1))
                    .map_or(0, |(i, _)| committed.len() - i);
                let step = Step {
                    replace,
                    replace_bytes: if replace == 0 { 0 } else { replace_bytes },
                    commit: zeroize::Zeroizing::new(commit.0.clone()),
                    provisional: zeroize::Zeroizing::new(provisional.0.clone()),
                };
                self.compose_apply(step, false).await
            }
            Compose::Finish => {
                let Some(p) = self.passage.as_ref() else {
                    return ended(None, false);
                };
                match p.composer.finish(p.last.as_ref()) {
                    Some(step) => self.compose_apply(step, true).await,
                    None => self.compose_close(true).await,
                }
            }
            Compose::Cancel => self.compose_close(false).await,
        }
    }

    async fn compose_begin(&mut self, field: FieldRef) -> Composed {
        if self.passage.is_some() {
            let _ = self.compose_close(false).await;
        }
        if field.protected || field.surface == 0 {
            debug(format_args!(
                "compose: protected or no field, nothing shown"
            ));
            return ended(Some(field), false);
        }
        let world = lock(&self.client).world();
        let Ok(world) = world else {
            return ended(Some(field), false);
        };
        if world.keyboard != field.surface {
            debug(format_args!(
                "compose: the field is not the keyboard destination"
            ));
            return ended(Some(field), true);
        }
        let protected = world.field_flags & (Field::PROTECTED_INPUT | Field::PROTECTED_APP) != 0;
        if protected {
            return ended(Some(field), false);
        }
        let opened = lock(&self.client).compose_open(world.generation, field.surface);
        match opened {
            Ok(o) => {
                let p = Passage {
                    composer: Composer::new(true, world.field_flags & FIELD_HOLDS_TEXT != 0),
                    field,
                    token: o.token,
                    generation: world.generation,
                    replaces: o.surrounding,
                    serial: o.serial,
                    last_sent: None,
                    input_ns: now_ns(),
                    last: None,
                };
                let report = p.report();
                self.passage = Some(p);
                report
            }
            Err(Failure::Changed) => ended(Some(field), true),
            // An X client, no enabled editor, a protected field: no pre-edit
            // here. The coordinator types the passage once instead.
            Err(e) => {
                debug(format_args!("compose: open refused {e:?}"));
                Composed {
                    inline: false,
                    ..ended(Some(field), false)
                }
            }
        }
    }

    /// One step into the field. A correction of committed text is taken
    /// back first and committed after only once the field shows it gone
    /// (`correct::take_back`). A refusal ends the passage there (focus
    /// moved, the token died, Stop); an uncertain answer is never retried.
    async fn compose_apply(&mut self, step: Step, finishing: bool) -> Composed {
        let Some(p) = self.passage.as_mut() else {
            return ended(None, false);
        };
        let (generation, surface, token) = (p.generation, p.field.surface, p.token);
        let mut ed = SeatEditor {
            client: &self.client,
            generation,
            surface,
            token,
            last_sent: &mut p.last_sent,
        };
        let mut result = Ok(());
        if step.replace > 0 {
            let committed = zeroize::Zeroizing::new(p.composer.committed().to_owned());
            let keep = committed.len() - step.replace_bytes;
            match take_back(&mut ed, &committed, keep).await {
                Ok(Corrected::Done(via)) => {
                    debug(format_args!(
                        "compose: committed text taken back by {via:?}"
                    ));
                }
                Ok(Corrected::Unconfirmed) => {
                    debug(format_args!(
                        "compose: a correction could not be confirmed, passage over"
                    ));
                    let report = Composed {
                        committed: committed[..keep].chars().count() as u32,
                        unconfirmed: true,
                        input_ns: now_ns(),
                        ..ended(Some(p.field), false)
                    };
                    let _ = lock(&self.client).compose_cancel(generation, surface, token);
                    self.passage = None;
                    return report;
                }
                Err(e) => result = Err(e),
            }
        }
        let result = match result {
            Ok(()) => ed.show(0, &step.commit, &step.provisional).await,
            Err(e) => Err(e),
        };
        match result {
            Ok(serial) => {
                p.composer.applied(&step);
                p.serial = serial;
                p.input_ns = now_ns();
                if finishing {
                    self.compose_close(true).await
                } else {
                    p.report()
                }
            }
            Err(e) => {
                debug(format_args!("compose: step refused {e:?}, passage over"));
                let field = p.field;
                let input_ns = p.input_ns;
                let committed = p.composer.committed().chars().count() as u32;
                // What was provisional when the field went away: some
                // applications (Chromium, Electron) keep a composition as
                // text when focus leaves the field.
                let provisional = p.composer.shown().chars().count() as u32;
                self.passage = None;
                Composed {
                    committed,
                    provisional,
                    input_ns,
                    ..ended(Some(field), e == Failure::Changed)
                }
            }
        }
    }

    /// End the passage: the pre-edit cleared, committed text kept. After a
    /// finish that committed text, the `Typed` receipt for a later send.
    async fn compose_close(&mut self, finished: bool) -> Composed {
        let Some(mut p) = self.passage.take() else {
            return ended(None, false);
        };
        if finished {
            // One `done` that changes nothing, after the last commit: Chrome
            // reports its text as it was before the latest `done` and only a
            // later one brings it up to date (PROOF, 17 December), so a check
            // of the field after Finish reads the text as it now is.
            let mut ed = SeatEditor {
                client: &self.client,
                generation: p.generation,
                surface: p.field.surface,
                token: p.token,
                last_sent: &mut p.last_sent,
            };
            let _ = ed.show(0, "", "").await;
        }
        let closed = lock(&self.client).compose_cancel(p.generation, p.field.surface, p.token);
        let mut report = p.report();
        report.ended = true;
        report.provisional = 0;
        match closed {
            Ok(serial) => {
                let committed = p.composer.committed();
                report.typed = (finished && !committed.is_empty()).then_some(seat::Typed {
                    field: p.field,
                    serial: serial.max(p.serial),
                    nonempty: !committed.trim().is_empty(),
                    generation: p.generation,
                });
            }
            Err(e) => {
                debug(format_args!("compose: close refused {e:?}"));
                report.moved = e == Failure::Changed;
            }
        }
        report
    }
}
