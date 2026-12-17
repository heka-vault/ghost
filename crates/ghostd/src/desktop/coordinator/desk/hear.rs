//! A complete decision finishes the turn. A dangling word, a cut-off
//! utterance or speech already in progress gets a bounded continuation.
use super::intent::Decision;
use super::*;

pub(super) const MAX_BYTES: usize = 512;

fn overflow() -> (Option<Decision>, Option<Utterance>) {
    (
        Some(Decision {
            too_long: true,
            ..Default::default()
        }),
        None,
    )
}

pub(super) fn dangling(words: &str) -> bool {
    matches!(
        normal(words).split_whitespace().last(),
        Some(
            "and"
                | "so"
                | "then"
                | "the"
                | "a"
                | "an"
                | "to"
                | "into"
                | "with"
                | "from"
                | "my"
                | "of"
                | "on"
                | "or"
        )
    )
}

pub(super) fn join(words: &mut String, more: &str) {
    // Overlap is an artefact of a VAD boundary. Never consume repeated
    // payload words, numbers or a deliberate repeated command.
    let tokens = words
        .split_whitespace()
        .rev()
        .take(4)
        .map(normal)
        .collect::<Vec<_>>();
    let head = more.split_whitespace().take(5).collect::<Vec<_>>();
    let skip = if understand::literal(words) || !dangling(words) && words.ends_with(['.', '!', '?'])
    {
        0
    } else {
        (1..=tokens.len().min(head.len().saturating_sub(1)))
            .rev()
            .find(|&n| {
                tokens[..n]
                    .iter()
                    .rev()
                    .zip(&head)
                    .all(|(a, b)| !a.is_empty() && a == &normal(b))
            })
            .unwrap_or_default()
    };
    let rest = head
        .get(skip)
        .map_or(more, |s| &more[s.as_ptr().addr() - more.as_ptr().addr()..]);
    words.push(' ');
    words.push_str(rest);
}

pub(super) fn immediate(words: &str) -> bool {
    matches!(
        route(words, None),
        Action::Stop(_) | Action::Off | Action::Exit | Action::Pause
    )
}

/// A second VAD onset can trail the first final slightly. A launch can be
/// the destination of a following sentence, and a read can be the condition
/// of the next action. Only wait for onset, never for a whole second final
/// unless the speaker has actually resumed talking.
fn may_continue(words: &str, in_thread: bool) -> bool {
    let plain = normal(words);
    if understand::literal(words) {
        return plain.starts_with("reply to ") && plain.split_whitespace().count() == 3;
    }
    let first = plain.split_whitespace().next();
    let starts = plain
        .strip_prefix("let s ")
        .or_else(|| plain.strip_prefix("please "))
        .unwrap_or(&plain);
    let ends_in_destination = matches!(
        plain.split_whitespace().last(),
        Some("editor" | "terminal" | "ide" | "browser" | "document")
    );
    (snapshot::launching(starts)
        && (ends_in_destination || intent::document::additions(words).is_some()))
        || starts.contains("browser go to ") && !words.trim_end_matches('.').contains('.')
        || matches!(first, Some("check" | "verify")) && !plain.contains(" then ")
        || first == Some("move") && !plain.contains(" to ")
        || starts.contains(" terminal ") && !plain.contains("show me ")
        || in_thread && !plain.contains(" plan")
}

impl Desk {
    pub(super) async fn gather(
        &mut self,
        controls: &mut dyn Controls,
        heard: &mut Utterance,
        rx: &mut mpsc::Receiver<Utterance>,
        partials: &mut Option<PartialWatch>,
    ) -> (Option<Decision>, Option<Utterance>) {
        let until = Instant::now() + Duration::from_secs(15);
        for _ in 0..8 {
            let plain = strip_address(&heard.words);
            if plain.len() > MAX_BYTES {
                return overflow();
            }
            let long = understand::needs_destination(&plain)
                || understand::pending_duration(&plain).is_some();
            let gap = if long {
                Duration::from_secs(3)
            } else {
                CONTINUE
            };
            let mut decision = None;
            let mut deadline = heard.recognized + gap;
            let grace = partials.is_some()
                && may_continue(
                    &plain,
                    self.pending.as_ref().is_some_and(|w| w.thread.is_some()),
                );
            // A partial address or a programming task can still carry an
            // essential limit. Allow the full normal gap for those clauses.
            let onset = if plain.to_lowercase().contains("go to ")
                || normal(&plain).contains(" terminal ")
            {
                heard.recognized + gap
            } else {
                heard.recognized + Duration::from_millis(420)
            };
            // A borrowed revision can still belong to this final. The
            // recognizer publishes its final revision after the transcript.
            // Only a new onset should prolong the wait.
            let next = {
                let decide = self.resolve(controls, &plain);
                tokio::pin!(decide);
                loop {
                    tokio::select! {
                        biased;
                        u=rx.recv()=>break u,
                        changed=async{
                            match partials.as_mut(){
                                Some(w)=>w.changed().await,
                                None=>std::future::pending().await,
                            }
                        }=>{
                            if changed.is_err(){*partials=None;continue}
                            if partials.as_mut().and_then(|w|w.borrow_and_update().clone()).is_some_and(|p|!p.is_final){
                                deadline=until;
                            }
                        }
                        d=&mut decide, if decision.is_none() && !long=>{
                            if !d.cut && !dangling(&plain) && deadline<until {
                                if !grace || Instant::now() >= onset {
                                    return (Some(d),None)
                                }
                                deadline=onset;
                            }
                            decision=Some(d);
                        }
                        _=tokio::time::sleep_until(deadline.min(until)), if decision.is_some() || long || deadline>=until=>{
                            if deadline>=until {return overflow()}
                            return (decision,None)
                        }
                    }
                }
            };
            let Some(next) = next else {
                return (decision, None);
            };
            if dictation::opening(&next.words).is_some() {
                return (None, Some(next));
            }
            // The recognizer publishes queued VAD onsets only after its
            // previous final. Do not count time spent decoding as silence.
            if !immediate(&next.words) && next.began > heard.recognized + gap {
                return (decision, Some(next));
            }
            #[cfg(test)]
            if std::env::var_os("GHOST_E2E_OUT").is_some() {
                HEARD.lock().unwrap().push(next.words.to_string());
            }
            if immediate(&next.words) {
                self.trial.segment(&next, &next.words);
                *heard = next;
                return (None, None);
            }
            join(&mut heard.words, &next.words);
            self.trial.segment(&next, &heard.words);
            heard.endpoint = next.endpoint;
            heard.recognized = next.recognized;
        }
        overflow()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test(start_paused = true)]
    async fn the_second_clause_can_take_longer_than_the_onset_window() {
        use super::super::tests::{Seat, heard};
        let (tx, mut rx) = mpsc::channel(1);
        let (watch, revisions) = tokio::sync::watch::channel(None);
        let mut first = heard("Open the text editor.");
        first.endpoint -= Duration::from_millis(1250);
        let mut desk = Desk::new(None);
        let mut seat = Seat::default();
        let mut partials = Some(revisions);
        let talk = async {
            tokio::time::sleep(Duration::from_millis(150)).await;
            let mut second = heard("And write the first 42 digits of pi.");
            watch.send_replace(Some(crate::wake::PartialWords::default()));
            tokio::time::sleep(Duration::from_secs(2)).await;
            second.endpoint = Instant::now();
            second.recognized = second.endpoint;
            tx.send(second).await.unwrap();
        };
        let (_, (_, deferred)) = tokio::join!(
            talk,
            desk.gather(&mut seat, &mut first, &mut rx, &mut partials)
        );
        assert!(deferred.is_none());
        assert_eq!(
            first.words.as_str(),
            "Open the text editor. And write the first 42 digits of pi."
        );
    }

    #[test]
    fn wait_for_an_onset_only_when_another_clause_can_bind() {
        for (words, wait) in [
            ("Open my IDE.", true),
            ("Open the text editor. Add a second line.", true),
            ("Type then add a second line.", false),
            ("Let's open our text editor. Create a new document.", true),
            ("Open my browser, go to example.", true),
            ("Open my browser, go to example.org.", false),
            ("Reply to Jordan.", true),
            ("Click Cancel.", false),
            ("Open the calculator.", false),
            ("Type open the editor.", false),
        ] {
            assert_eq!(may_continue(words, false), wait, "{words}");
        }
    }

    #[test]
    fn overlap_never_edits_the_payload_or_repeats_the_conjunction() {
        for (first, second, expected) in [
            ("Save and", "and close", "Save and close"),
            ("Save and.", "and close", "Save and. close"),
            ("Put notes on the", "on the left", "Put notes on the left"),
            ("Type very", "very good", "Type very very good"),
            ("Click Save.", "Save again.", "Click Save. Save again."),
            ("Open café", "café now", "Open café now"),
        ] {
            let mut words = first.to_owned();
            join(&mut words, second);
            assert_eq!(words, expected, "{first} | {second}");
        }
    }
}
