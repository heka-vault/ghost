//! A longer-lived *question* tied to one continuously tracked control.
//! Never issue or extend an input ticket here.

use super::*;
use crate::desktop::evidence::{Reader, Ticket};

pub struct Review<'a> {
    pending: Pending<'a>,
    pixels: &'a [u8],
    reader: &'a Reader,
    ticket: &'a Ticket,
}

pub struct Reviewed<'a> {
    reply: Reply,
    pixels: &'a [u8],
    reader: &'a Reader,
    ticket: &'a Ticket,
}

impl<'a> Review<'a> {
    /// Supply the ticket for the latest crop, and keep the crop rectangle,
    /// mapping and offer fixed within the context epoch. Queue immediately.
    pub fn new(
        observation: Observation,
        question: Question<'a>,
        awake: bool,
        privacy: Privacy,
        cancel: CancellationToken,
        reader: &'a Reader,
        ticket: &'a Ticket,
    ) -> Option<Self> {
        let pixels = match &question {
            Question::Locate { crop, .. } | Question::Icon { crop } => crop.png,
            Question::Change { current, .. } => current.png,
            Question::Compare { after, .. } | Question::Effect { after, .. } => after.png,
            _ => return None,
        };
        let deadline = Instant::now() + Duration::from_millis(450);
        let pending = Pending::new(observation, question, awake, privacy, deadline, cancel)?;
        reader.still(ticket).current().then_some(Self {
            pending,
            pixels,
            reader,
            ticket,
        })
    }

    pub async fn ask(self, client: &dyn Jev) -> Option<Reviewed<'a>> {
        if !self.reader.still(self.ticket).current() {
            return None;
        }
        Some(Reviewed {
            reply: self.pending.ask(client).await?,
            pixels: self.pixels,
            reader: self.reader,
            ticket: self.ticket,
        })
    }
}

impl Reviewed<'_> {
    /// Re-encode the same rectangle on a newer frame. Pass its production
    /// time on the monotonic clock, never the time encoding finished.
    pub fn take(self, fresh: Crop<'_>, produced: Instant) -> Option<Answer> {
        revalidate(self.reply, self.pixels, fresh, produced, || {
            self.reader.still(self.ticket).current()
        })
    }
}

fn revalidate(
    reply: Reply,
    original: &[u8],
    fresh: Crop<'_>,
    produced: Instant,
    still: impl FnOnce() -> bool,
) -> Option<Answer> {
    let now = fresh.observation;
    let old = reply.observation;
    if fresh.privacy != Privacy::Clear
        || now.context != old.context
        || now.step != old.step
        || now.generation <= old.generation
        || original != fresh.png
        || !still()
        || Instant::now().checked_duration_since(produced)? >= Duration::from_millis(100)
    {
        return None;
    }
    reply.take(old)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::anticipate::Context;

    #[tokio::test(start_paused = true)]
    async fn recheck_after_network_delay() {
        let old = Observation {
            context: Context {
                session: 1,
                turn: 1,
                mode: Mode::Desktop,
                epoch: 1,
                revision: 1,
            },
            generation: 1,
            step: 1,
        };
        for (delay, age, generation, step, same, current, accept) in [
            (155, 12, 2, 1, true, true, true),
            (155, 100, 2, 1, true, true, false),
            (155, 12, 1, 1, true, true, false),
            (155, 12, 2, 2, true, true, false),
            (155, 12, 2, 1, false, true, false),
            (155, 12, 2, 1, true, false, false),
            (450, 12, 2, 1, true, true, false),
        ] {
            let reply = Reply {
                observation: old,
                expires: Instant::now() + Duration::from_millis(450),
                cancel: CancellationToken::new(),
                answer: Answer::Icon(Icon::Back),
            };
            tokio::time::advance(Duration::from_millis(delay)).await;
            let fresh = Crop {
                observation: Observation {
                    generation,
                    step,
                    ..old
                },
                privacy: Privacy::Clear,
                png: if same { b"same" } else { b"other" },
            };
            let answer = revalidate(
                reply,
                b"same",
                fresh,
                Instant::now() - Duration::from_millis(age),
                || current,
            );
            assert_eq!(
                answer.is_some(),
                accept,
                "{delay} {age} {generation} {step} {same} {current}"
            );
        }
    }
}
