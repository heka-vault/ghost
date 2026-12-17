//! Desktop memory in the coordinator (issue #256). Every action is recorded
//! as a typed kind after its own reply, with memory's offer said after it.
//! Memory ranks and names things; it never acts. A remembered step is found
//! again on a fresh observation and done through the usual ticket.
use std::time::Instant;

use async_trait::async_trait;
use ghost_core::desktop_memory::{App, Family, Route, Step};

use super::desk::journal;
use super::{Controls, Menu, ObservationId, Reply, navigation};
use crate::desktop::memory::{self, Answer, Found, Record, fresh, record};
use crate::desktop::{effort, hands, targets, windows};

/// Record an action and say memory's offer, if any, after the reply.
pub(super) async fn keep(controls: &mut dyn Controls, reply: &mut Reply, r: Record) {
    if controls.memory().is_none() {
        return;
    }
    let app = controls.focused_app().await;
    if let Some(offer) = controls.memory().and_then(|m| m.record(app.as_ref(), r)) {
        reply.line.push(' ');
        reply.line.push_str(&offer);
    }
}

/// A click by name from the screen, as the journal keeps it: the label as
/// the operator's cue and the pointer as the route. Never the screen's text.
pub(super) fn clicked(label: &str, seen: hands::Seen, elapsed: std::time::Duration) -> Record {
    use targets::Outcome as T;
    let outcome = match seen {
        hands::Seen::Clicked { changed: true } => T::Done,
        hands::Seen::Clicked { changed: false } => T::Unchanged,
        hands::Seen::NotFound => return record::not_found(None, label, false, elapsed),
        hands::Seen::Ambiguous(_) => return record::not_found(None, label, true, elapsed),
        hands::Seen::Changed | hands::Seen::Duplicate => T::TargetChanged,
        hands::Seen::Unavailable => T::Blocked,
        hands::Seen::Uncertain => T::Uncertain,
    };
    record::activation("label", label, "click", Some(label), &outcome, elapsed).via(Route::Pointer)
}

/// The name an adopted alias stands for in the application in front, so
/// the lookup uses the control's own name. The control is still found afresh.
pub(super) async fn alias(controls: &mut dyn Controls, words: &str) -> Option<(String, String)> {
    controls.memory()?;
    let app = controls.focused_app().await?;
    let target = controls.memory()?.alias(&app.id, words)?;
    Some((app.id, target.name?))
}

/// Read an offered page with the operator's past picks for these words
/// first. The numbers stay as drawn; only the reading order changes.
pub(super) async fn rank(
    controls: &mut dyn Controls,
    words: &str,
    choices: &[targets::Choice],
    reply: &mut Reply,
) {
    if controls.memory().is_none() {
        return;
    }
    let Some(app) = controls.focused_app().await else {
        return;
    };
    let Some(order) = controls.memory().map(|m| m.rank(&app.id, words, choices)) else {
        return;
    };
    if let Some(Menu::Controls(_, page)) = &mut reply.menu {
        let position = |n: u64| order.iter().position(|&o| o == n).unwrap_or(usize::MAX);
        page.items.sort_by_key(|item| position(item.number));
        reply.line = reply.menu.as_ref().map(Menu::read).unwrap_or_default();
    }
}

/// A memory phrase: what Ghost did, a replay, back to it, or a yes.
pub(super) async fn answer(controls: &mut dyn Controls, command: memory::Command) -> Option<Reply> {
    let app = controls.focused_app().await;
    let kind = match command {
        memory::Command::WhatDid | memory::Command::WhatWentWrong | memory::Command::Know(_) => {
            super::Kind::Answer
        }
        _ => super::Kind::Receipt,
    };
    let answer = controls.memory()?.handle(command, app.as_ref());
    Some(match answer {
        Answer::Say(line) => Reply::classified(line, kind),
        Answer::Pass => return None,
        Answer::Back(bookmark) => back(controls, &bookmark.app).await,
        Answer::Replay(replay, line) => {
            let mut taken = Vec::new();
            let (progress, blocked) = {
                let mut hands = Steps {
                    controls: &mut *controls,
                    app: app.map(|a| a.id),
                    observed: None,
                    windows: None,
                    blocked: None,
                };
                let progress = replay
                    .run(&mut hands, |step: &Step, r| taken.push((step.clone(), r)))
                    .await;
                (progress, hands.blocked)
            };
            let Some(m) = controls.memory() else {
                return Some(Reply::note(line));
            };
            for (step, r) in taken {
                m.record_step(&replay, &step, r);
            }
            let end = m.replayed(&replay, &progress);
            if let Some(why) = blocked {
                return Some(Reply::note(why));
            }
            Reply::receipt(if line.is_empty() {
                end
            } else {
                format!("{line} {end}")
            })
        }
    })
}

/// "Back to it": the bookmarked application's window, found afresh.
async fn back(controls: &mut dyn Controls, app: &str) -> Reply {
    let (id, menu) = match controls.windows().await {
        Ok(pair) => pair,
        Err(e) => return Reply::note(e.spoken()),
    };
    let key = |p: &windows::Place| {
        p.app_id
            .as_deref()
            .map(|a| fresh::app_key(a.strip_suffix(".desktop").unwrap_or(a)).to_owned())
    };
    let mut matching = menu
        .places
        .iter()
        .filter(|p| key(p).as_deref() == Some(fresh::app_key(app)));
    match (matching.next(), matching.next()) {
        (Some(place), None) => {
            let handle = place.handle.clone();
            if let Err(why) = journal::recall(controls, None) {
                return Reply::note(why);
            }
            navigation::run(controls, id, windows::Command::Focus(handle)).await
        }
        (Some(_), Some(_)) => {
            Reply::note("That application has more than one window. Say list windows.")
        }
        (None, _) => Reply::note("That application isn't open now."),
    }
}

/// A replay's hands: every step is found on a fresh observation and done
/// once through the same controls as a spoken command.
struct Steps<'a> {
    controls: &'a mut dyn Controls,
    app: Option<String>,
    observed: Option<ObservationId>,
    windows: Option<(ObservationId, windows::Menu)>,
    blocked: Option<&'static str>,
}

#[async_trait]
impl memory::Hands for Steps<'_> {
    async fn find(&mut self, step: &Step) -> Result<Found, fresh::Fresh> {
        self.observed = None;
        self.windows = None;
        if matches!(step.family, Family::Window | Family::OpenApp) {
            let (id, menu) = self
                .controls
                .windows()
                .await
                .map_err(|_| fresh::Fresh::Missing)?;
            let index = fresh::window(step, &menu.places)?;
            self.windows = Some((id, menu));
            return Ok(Found {
                index: index as u64,
            });
        }
        let view = self
            .controls
            .observe(None)
            .await
            .map_err(|_| fresh::Fresh::Missing)?;
        match fresh::control(step, self.app.as_deref(), &view.choices) {
            fresh::Fresh::One(number) => {
                self.observed = Some(view.id);
                Ok(Found { index: number })
            }
            other => Err(other),
        }
    }

    async fn act(&mut self, step: &Step, found: Found) -> Record {
        let started = Instant::now();
        if let Some((id, menu)) = self.windows.take() {
            let Some(place) = menu.places.get(found.index as usize) else {
                return record::cancelled(step.family, started.elapsed());
            };
            let handle = place.handle.clone();
            if let Err(why) = journal::recall(self.controls, None) {
                self.blocked = Some(why);
                return record::cancelled(step.family, started.elapsed());
            }
            let result = self
                .controls
                .navigate(id, windows::Command::Focus(handle.clone()))
                .await;
            if result == Err(windows::Failure::Uncertain) {
                self.controls.cancel();
            }
            return record::window(&windows::Command::Focus(handle), &result, started.elapsed());
        }
        let Some(id) = self.observed.take() else {
            return record::cancelled(step.family, started.elapsed());
        };
        let verb = if step.verb.is_empty() {
            "click"
        } else {
            step.verb.as_str()
        };
        let name = step
            .target
            .as_ref()
            .and_then(|t| t.name.as_deref())
            .unwrap_or_default();
        if let Err(why) = journal::recall(self.controls, Some((name, verb))) {
            self.blocked = Some(why);
            return record::cancelled(step.family, started.elapsed());
        }
        let outcome = self.controls.perform(id, found.index, verb).await;
        if outcome == targets::Outcome::Uncertain {
            self.controls.cancel();
        }
        let (role, name) = step
            .target
            .as_ref()
            .map(|t| (t.role.clone(), t.name.clone().unwrap_or_default()))
            .unwrap_or_default();
        record::activation(&role, &name, verb, None, &outcome, started.elapsed())
    }
}

/// The application in front, as memory keys it.
pub(super) fn app(id: &str) -> Option<App> {
    App::new(id, "", None)
}

/// A fewer-words command the coordinator owns. Short cues are adopted per
/// application through memory and need a spoken opt-in; the shortlist,
/// split questions and handles have no delivered view to refer to yet, so
/// they say so and never act.
pub(super) async fn effort(controls: &mut dyn Controls, command: effort::Command) -> Reply {
    use effort::memory::EffortMemory;
    let on = matches!(command, effort::Command::EnableCues);
    if !on && !matches!(command, effort::Command::DisableCues) {
        return Reply::note("I don't have a short list open now. Say show choices.");
    }
    let Some(app) = controls.focused_app().await else {
        return Reply::note("I can't tell which application is in front.");
    };
    let Some(mut store) = controls.memory().and_then(|m| m.store()).map(Effort) else {
        return Reply::note("I can't reach my memory right now.");
    };
    let key = Effort::app(&app.id);
    let mut adoption = store.load_adoption(key).ok().flatten().unwrap_or_default();
    adoption.cues = if on {
        effort::Cues {
            windows: true,
            choices: true,
            read: true,
            next: true,
            back: true,
        }
    } else {
        effort::Cues::default()
    };
    match (store.save_adoption(key, &adoption), on) {
        (Err(()), _) => Reply::note("I couldn't keep that. The full commands still work."),
        (Ok(()), true) => {
            Reply::receipt("Short cues on here: windows, choices, read, next and back.")
        }
        (Ok(()), false) => Reply::receipt("Short cues off here."),
    }
}

/// [effort::memory::EffortMemory] over the desktop memory store. Keys are
/// opaque numbers: an application's is a hash of its memory key.
pub(super) struct Effort(pub std::sync::Arc<ghost_core::store::Store>);

impl Effort {
    pub(super) fn app(id: &str) -> effort::Id {
        use sha2::{Digest, Sha256};
        let digest = Sha256::digest(fresh::app_key(id).as_bytes());
        u64::from_be_bytes(digest[..8].try_into().expect("eight bytes"))
    }
}

fn cues_json(c: effort::Cues) -> serde_json::Value {
    serde_json::json!([c.windows, c.choices, c.read, c.next, c.back])
}

fn cues_from(v: &serde_json::Value) -> Option<effort::Cues> {
    let flags: Vec<bool> = v
        .as_array()?
        .iter()
        .map(serde_json::Value::as_bool)
        .collect::<Option<_>>()?;
    let [windows, choices, read, next, back] = flags.try_into().ok()?;
    Some(effort::Cues {
        windows,
        choices,
        read,
        next,
        back,
    })
}

impl effort::memory::EffortMemory for Effort {
    type Error = ();

    fn load_adoption(&self, app: effort::Id) -> Result<Option<effort::memory::Adoption>, ()> {
        let Some(raw) = self
            .0
            .desktop_effort(&format!("adoption/{app}"))
            .map_err(drop)?
        else {
            return Ok(None);
        };
        let v: serde_json::Value = serde_json::from_str(&raw).map_err(drop)?;
        let aliases: Vec<effort::Id> = v["aliases"]
            .as_array()
            .ok_or(())?
            .iter()
            .map(serde_json::Value::as_u64)
            .collect::<Option<_>>()
            .ok_or(())?;
        if aliases.len() > effort::MAX_CHOICES {
            return Err(());
        }
        Ok(Some(effort::memory::Adoption {
            cues: cues_from(&v["cues"]).ok_or(())?,
            aliases,
        }))
    }

    fn save_adoption(
        &mut self,
        app: effort::Id,
        adoption: &effort::memory::Adoption,
    ) -> Result<(), ()> {
        if adoption.aliases.len() > effort::MAX_CHOICES {
            return Err(());
        }
        let value =
            serde_json::json!({"cues": cues_json(adoption.cues), "aliases": adoption.aliases});
        self.0
            .set_desktop_effort(&format!("adoption/{app}"), &value.to_string())
            .map_err(drop)
    }

    fn load_resume_stack(&self) -> Result<Vec<effort::resume::Bookmark>, ()> {
        use effort::resume::{Bookmark, Location, Place};
        let Some(raw) = self.0.desktop_effort("resume").map_err(drop)? else {
            return Ok(Vec::new());
        };
        let rows: Vec<[u64; 4]> = serde_json::from_str(&raw).map_err(drop)?;
        if rows.len() > effort::resume::MAX_BOOKMARKS {
            return Err(());
        }
        rows.into_iter()
            .map(|[app, kind, id, revision]| {
                let place = match kind {
                    0 => Place::Thread(id),
                    1 => Place::Document(id),
                    _ => return Err(()),
                };
                Ok(Bookmark {
                    location: Location { app, place },
                    revision,
                })
            })
            .collect()
    }

    fn save_resume_stack(&mut self, stack: &[effort::resume::Bookmark]) -> Result<(), ()> {
        use effort::resume::Place;
        let keep = &stack[stack.len().saturating_sub(effort::resume::MAX_BOOKMARKS)..];
        let rows: Vec<[u64; 4]> = keep
            .iter()
            .map(|b| match b.location.place {
                Place::Thread(id) => [b.location.app, 0, id, b.revision],
                Place::Document(id) => [b.location.app, 1, id, b.revision],
            })
            .collect();
        let value = serde_json::to_string(&rows).map_err(drop)?;
        self.0.set_desktop_effort("resume", &value).map_err(drop)
    }
}
