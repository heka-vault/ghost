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
                                return (Some(d),None)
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
            if !immediate(&next.words) && next.began > heard.endpoint + gap {
                return (decision, Some(next));
            }
            #[cfg(test)]
            if std::env::var_os("GHOST_E2E_OUT").is_some() {
                HEARD.lock().unwrap().push(next.words.to_string());
            }
            if immediate(&next.words) {
                *heard = next;
                return (None, None);
            }
            join(&mut heard.words, &next.words);
            heard.endpoint = next.endpoint;
            heard.recognized = next.recognized;
        }
        overflow()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
