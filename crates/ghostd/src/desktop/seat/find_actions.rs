//! A numbered search belongs to one seat. Each output has its own overlap
//! history, but the visible numbers form one sequence across outputs.
use super::*;
use crate::desktop::world::Desktop;

#[derive(PartialEq, Eq, Clone, Copy)]
struct Owner {
    surface: u64,
    output: u32,
    epoch: u64,
    generation: u64,
}

impl Owner {
    fn from(d: &Desktop) -> Option<Self> {
        Some(Self {
            surface: d.focused?,
            output: d.focused_window()?.output?.try_into().ok()?,
            epoch: d.epoch,
            generation: d.generation,
        })
    }

    fn current(self, stamp: Stamp) -> bool {
        self.epoch == stamp.epoch && self.generation == stamp.generation
    }
}

pub(super) struct Scan {
    words: String,
    owner: Option<Owner>,
    pages: HashMap<u32, Search>,
    count: u32,
    moved: bool,
}

impl Scan {
    fn new(words: &str, owner: Option<Owner>) -> Self {
        Self {
            words: words.into(),
            owner,
            pages: HashMap::new(),
            count: 0,
            moved: false,
        }
    }

    fn can_continue(&self, words: &str, owner: Option<Owner>) -> bool {
        self.moved && self.words == words && self.owner == owner && owner.is_some()
    }
}

/// One successful downward page authorizes one continuation. Never bridge
/// over a skipped page, an uncertain submission or an unrelated window.
pub(super) fn scrolled(scan: &mut Option<Scan>, action: &seat::ScrollPage, done: Done) -> Done {
    let v = action.view;
    let owner = Owner {
        surface: v.surface,
        output: v.output,
        generation: v.generation,
        epoch: v.epoch,
    };
    if let Some(s) = scan {
        if !s.moved
            && s.owner == Some(owner)
            && action.direction == seat::ScrollDirection::Down
            && done.outcome == Outcome::Verified
            && done.count == 1
        {
            s.moved = true;
        } else {
            *scan = None;
        }
    }
    done
}

impl Desk {
    pub(super) async fn find(&mut self, words: &str) -> Done {
        self.search = None;
        let owner = self.model_now().as_deref().and_then(Owner::from);
        let done = self.number(Scan::new(words, owner), words).await;
        // Keep the original spoken query even when a singular fallback
        // matched. The stored per-output searches retain the actual terms.
        match words.strip_suffix('s') {
            Some(one)
                if done.count == 0 && done.outcome == Outcome::Unverified && one.len() > 2 =>
            {
                self.number(Scan::new(words, owner), one).await
            }
            _ => done,
        }
    }

    pub(super) async fn find_next(&mut self, words: &str) -> Done {
        // Consume even on a failed alignment. A second attempt must never
        // reuse a previous scroll or start numbering again from one.
        let owner = self.model_now().as_deref().and_then(Owner::from);
        let Some(scan) = self.search.take().filter(|s| s.can_continue(words, owner)) else {
            return Done::refused(Outcome::Changed);
        };
        self.number(scan, words).await
    }

    async fn number(&mut self, mut scan: Scan, words: &str) -> Done {
        let mut times = Times::default();
        let start = now_ns();
        let next = std::mem::take(&mut scan.moved);
        let nodes = match (next, scan.owner) {
            (true, Some(owner)) => vec![owner.output],
            (true, None) => return Done::refused(Outcome::Changed),
            (false, _) => self.capture.nodes(),
        };
        let mut aligned = false;
        for node in nodes {
            let Some(mut search) = (if next {
                scan.pages.remove(&node)
            } else {
                Search::new(words)
            }) else {
                return Done::refused(Outcome::Refused);
            };
            let Some(stamp) = self.export(node, start, HOVER, |s| s.commit != 0).await else {
                continue;
            };
            let Some(frame) = self.frame(node) else {
                continue;
            };
            let stamp = frame.stamp().unwrap_or(stamp);
            if next && !scan.owner.is_some_and(|owner| owner.current(stamp)) {
                return Done::refused(Outcome::Changed);
            }
            times.evidence_ns = times.evidence_ns.max(stamp.sample_ns);
            let mut index = Index::default();
            if index.update(frame.clone()).await.is_none() {
                continue;
            }
            let Some(lines) = index.lines(&frame) else {
                continue;
            };
            let Ok(hits) = search.page(stamp, lines) else {
                debug(format_args!("find: page refused on output {node}"));
                continue;
            };
            debug(format_args!(
                "find: {} lines, {} hits on output {node}",
                lines.len(),
                hits.len()
            ));
            if !hits.is_empty() {
                // Compare only the marked text. A caret elsewhere can blink.
                let Some(now) = self.frame(node) else {
                    continue;
                };
                if !Arc::ptr_eq(&now, &frame)
                    && now
                        .changed_since(&frame)
                        .is_some_and(|c| hits.iter().any(|h| overlaps(c, h.rect)))
                {
                    continue;
                }
                if times.permit_ns == 0 {
                    times.permit_ns = now_ns();
                }
                let Ok(first) = u8::try_from(scan.count + 1) else {
                    return Done::refused(Outcome::Unavailable);
                };
                let read = stamp.sample_ns.saturating_sub(1);
                match self
                    .submit(
                        node,
                        read,
                        |s| s.generation == stamp.generation && s.epoch == stamp.epoch,
                        |c| c.show_matches(first, hits),
                    )
                    .await
                {
                    Ok(_) => {
                        times.input_ns = now_ns();
                        scan.count += hits.len() as u32;
                    }
                    Err(Failure::Uncertain) => return uncertain(times),
                    Err(e) => {
                        debug(format_args!("find: marks refused {e:?}"));
                        return Done::refused(Outcome::Changed);
                    }
                }
            }
            aligned = true;
            scan.pages.insert(node, search);
        }
        if next && !aligned {
            return Done::refused(Outcome::Changed);
        }
        times.verified_ns = now_ns();
        let count = scan.count;
        if count > 0
            && scan
                .owner
                .is_some_and(|o| scan.pages.contains_key(&o.output))
        {
            self.search = Some(scan);
        }
        Done {
            times,
            count,
            ..Done::refused(if count > 0 {
                Outcome::Verified
            } else {
                Outcome::Unverified
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_verified_scroll_in_the_search_window_allows_continuation() {
        let owner = Owner {
            surface: 4,
            output: 2,
            epoch: 11,
            generation: 3,
        };
        let page = seat::ScrollPage {
            view: seat::Viewport {
                surface: 4,
                output: 2,
                epoch: 11,
                generation: 3,
                frame_ns: 10,
                rect: [0, 0, 200, 200],
            },
            region: [0, 0, 200, 200],
            pointer: [100, 100],
            direction: seat::ScrollDirection::Down,
            detents: 10,
        };
        let scan = || Some(Scan::new("query", Some(owner)));
        let allowed = |s: &Option<Scan>| {
            s.as_ref()
                .is_some_and(|s| s.can_continue("query", Some(owner)))
        };
        let moved = || Done {
            count: 1,
            ..Done::refused(Outcome::Verified)
        };
        let mut state = scan();
        assert!(!allowed(&state));
        scrolled(&mut state, &page, moved());
        assert!(allowed(&state));
        let s = state.as_ref().unwrap();
        assert!(!s.can_continue("other", Some(owner)));
        for changed in [
            Owner {
                surface: 5,
                ..owner
            },
            Owner { epoch: 12, ..owner },
            Owner {
                generation: 4,
                ..owner
            },
        ] {
            assert!(!s.can_continue("query", Some(changed)));
        }
        scrolled(&mut state, &page, moved());
        assert!(!allowed(&state));
        for done in [
            Done::refused(Outcome::Verified),
            Done {
                outcome: Outcome::Unverified,
                ..moved()
            },
        ] {
            let mut state = scan();
            scrolled(&mut state, &page, done);
            assert!(!allowed(&state));
        }
        let mut state = scan();
        let mut other = page;
        other.view.surface += 1;
        scrolled(&mut state, &other, moved());
        assert!(!allowed(&state));
    }
}
