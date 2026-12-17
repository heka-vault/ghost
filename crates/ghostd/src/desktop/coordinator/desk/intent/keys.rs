//! One keyboard destination and a reviewed shortcut, never arbitrary keys.
//! The session's application table owns the actual chord and its proof.
use super::*;
use world::Chord;

#[derive(Clone, Copy)]
pub(in crate::desktop::coordinator::desk) struct Shortcut {
    id: u64,
    generation: u64,
    surface: u64,
    pub chord: Chord,
}

pub(super) fn proposal(d: &world::Desktop, words: &str) -> Option<Plan> {
    use Chord::*;
    let window = d.focused_window()?;
    let surface = d.keyboard?;
    let app = window
        .desktop_id
        .as_deref()
        .and_then(|id| d.apps.get(id))
        .or_else(|| d.apps.owner_of(&window.app_id));
    let kind = world::kind_of(app, &window.app_id);
    let terminal = matches!(kind, world::Kind::Terminal | world::Kind::Foot);
    let shortcut = |chord, label| {
        let mut step = Bound::action(Operation::Activate, label, "", Evidence::Changed);
        step.binding = Some(Binding::Key(Shortcut {
            id: window.id,
            generation: d.generation,
            surface,
            chord,
        }));
        step
    };
    let plain = normal(words);
    let request = ["please ", "could you ", "can you "]
        .iter()
        .find_map(|p| plain.strip_prefix(p))
        .unwrap_or(&plain);
    static NAMED: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)^(?:(?:please|could you|can you) )?save(?: it| this| the document| the file)? as (.+)$").unwrap()
    });
    if let Some(parts) = NAMED.captures(words)
        && !understand::compound(words)
    {
        let mut save = shortcut(SaveAs, "Save As");
        save.destination = filename(parts.get(1)?.as_str())?.into();
        return Some(Plan::one("Save As with the spoken file name", save));
    }
    let (name, chord) = match request {
        "press enter" | "hit enter" | "press return" | "run it" | "go" => ("press Enter", Submit),
        "new document" | "open a new document" | "create a new document" | "new file" => {
            ("new document", New)
        }
        "save as" => ("Save As", SaveAs),
        "open document" | "open a file" => ("Open", Open),
        "close tab" | "close the tab" | "close this document" | "close the document" => {
            ("Close", Close)
        }
        "quit" | "quit the app" | "quit this application" => ("Quit", Quit),
        "undo" | "undo that" => ("Undo", Undo),
        "redo" | "redo that" => ("Redo", Redo),
        "select all" | "select everything" => ("Select all", SelectAll),
        "copy" | "copy this" | "copy it" | "copy that" => ("Copy", Copy),
        "cut" | "cut this" | "cut it" => ("Cut", Cut),
        "paste" | "paste it" | "paste that" => ("Paste", Paste),
        "find" | "open find" => ("Find", Find),
        "escape" | "press escape" => ("Escape", Escape),
        "next field" | "press tab" => ("Next field", NextField),
        _ => {
            // Only verbs and the boundaries of the payload are recognized.
            // Keep case, punctuation and the literal bytes between them.
            static TYPE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
                regex::Regex::new(r"(?i)^(?:(?:please|could you|can you) )?type (.+?)\s+(?:and |then |and then )(press enter|hit enter|save(?: it)?)[.!?]*$").unwrap()
            });
            static RUN: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
                regex::Regex::new(r"(?i)^(?:(?:please|could you|can you) )?run (.+)$").unwrap()
            });
            let typed = TYPE.captures(words);
            let run = terminal.then(|| RUN.captures(words)).flatten();
            if let Some(parts) = typed.as_ref().or(run.as_ref()) {
                let payload = parts.get(1)?.as_str();
                if payload.is_empty()
                    || payload.chars().any(char::is_control)
                    || dictation::opening(words).is_some()
                    || payload.starts_with(['"', '\'', '“', '‘'])
                        && understand::unquote(payload) == payload
                {
                    return None;
                }
                let saving = parts
                    .get(2)
                    .is_some_and(|m| normal(m.as_str()).starts_with("save"));
                let mut plan = Plan::one(
                    "type literal text",
                    Bound::action(Operation::Type, payload, "", Evidence::Literal),
                );
                let label = if saving { "Save" } else { "press Enter" };
                plan.names.push(label);
                plan.steps
                    .push((shortcut(if saving { Save } else { Submit }, label), false));
                return Some(plan);
            }
            let (save, then) = request.split_once(" and ").unwrap_or((request, ""));
            if !matches!(
                save,
                "save"
                    | "save it"
                    | "save this"
                    | "save the document"
                    | "save this document"
                    | "save the file"
                    | "save this file"
            ) {
                return None;
            }
            let mut plan = Plan::one("Save", shortcut(Save, "Save"));
            if !then.is_empty() {
                let (label, chord) = match then.trim_start_matches("then ") {
                    "close" | "close it" | "close the document" | "close the window" => {
                        ("Close", Close)
                    }
                    "quit" | "quit the app" => ("Quit", Quit),
                    _ => return None,
                };
                plan.names.push(label);
                plan.steps.push((shortcut(chord, label), false));
            }
            return Some(plan);
        }
    };
    Some(Plan::one(name, shortcut(chord, name)))
}

/// Preserve the known first action even when the remainder wasn't
/// recognized as a whole procedure. Only a vote about the continuation
/// can select Close. No token from the request is rewritten.
pub(super) fn after_save(d: &world::Desktop, words: &str) -> Option<(String, Vec<Plan>)> {
    if words.contains(['"', '“', '”', '‘', '’']) || !addressed(words) {
        return None;
    }
    let heard = normal(words);
    let (head, tail) = heard.split_once(" and ")?;
    if !addressed(tail)
        || tail.split_whitespace().count() > 4
        || tail
            .split_whitespace()
            .any(|w| matches!(w, "not" | "never" | "without" | "don" | "dont" | "no"))
    {
        return None;
    }
    let save = proposal(d, head)?;
    let [(first, _)] = save.steps.as_slice() else {
        return None;
    };
    let Some(Binding::Key(k)) = first.binding else {
        return None;
    };
    if k.chord != Chord::Save {
        return None;
    }
    let mut both = save.clone();
    let mut close = Bound::action(Operation::Activate, "Close", "", Evidence::Changed);
    close.binding = Some(Binding::Key(Shortcut {
        chord: Chord::Close,
        ..k
    }));
    both.steps.push((close, false));
    both.names.push("close the saved document");
    Some((tail.to_owned(), vec![save, both]))
}

impl Shortcut {
    pub(in crate::desktop::coordinator::desk) async fn dispatch(
        self,
        desk: &mut Desk,
        controls: &mut dyn Controls,
        mut t: Trace,
    ) -> Trace {
        t.kind = "keys";
        let Some(d) = snapshot::get(controls).await else {
            t.outcome = Some(Outcome::Unavailable);
            t.said = "I lost the window.".into();
            return t;
        };
        let field = d.field;
        if d.generation != self.generation
            || d.focused != Some(self.id)
            || d.keyboard != Some(self.surface)
            || d.window(self.id).is_none()
            || field.is_some_and(|f| {
                f.protected && !matches!(self.chord, Chord::Escape | Chord::NextField)
            })
        {
            t.outcome = Some(Outcome::Changed);
            t.said = "The keyboard destination changed. I stopped there.".into();
            return t;
        }
        if self.chord == Chord::Submit
            && !desk.draft.as_ref().is_some_and(|draft| {
                draft.typed.generation == d.generation
                    && draft.typed.nonempty
                    && draft.owner(Some(&d)) == Some(self.id)
                    && field.is_some_and(|f| {
                        f.surface == draft.typed.field.surface && f.nonempty != Some(false)
                    })
            })
        {
            t.outcome = Some(Outcome::Refused);
            t.said = "I couldn't verify the text to submit.".into();
            return t;
        }
        // Saving preserves the verified text in the same editor. Any
        // other shortcut can change the text or consume the submission.
        let saved_draft = desk
            .draft
            .take()
            .filter(|draft| self.chord == Chord::Save && draft.owner(Some(&d)) == Some(self.id));
        let Ok(done) = act(
            controls,
            Request::Keys {
                window: seat::WindowTarget::Id(self.id),
                chord: self.chord,
            },
        )
        .await
        else {
            return journal::blocked(t);
        };
        t.record(&done);
        if matches!(done.reason, Some(seat::Reason::AsksForName))
            && matches!(self.chord, Chord::Save | Chord::SaveAs)
            && done.outcome == Outcome::Verified
        {
            // A verified dialog is not a verified save.
            t.effect = Some(false);
            t.needs_name = true;
            desk.naming = Dialog::observed(controls, self).await;
        } else if matches!(done.reason, Some(seat::Reason::AsksToSave)) {
            t.effect = Some(false);
            t.said = "The app is asking whether to save.".into();
        } else if done.outcome != Outcome::Verified {
            t.said = done
                .reason
                .map(|r| r.spoken())
                .unwrap_or_else(|| format!("I couldn't verify {:?}.", self.chord));
        } else if matches!(self.chord, Chord::Save | Chord::SaveAs)
            && (!proof::ordered(&done.times)
                || snapshot::get(controls).await.is_none_or(|now| {
                    now.focused != Some(self.id)
                        || now.generation != self.generation
                        || now.window(self.id).is_none_or(|w| {
                            let title = w.title.trim();
                            title.starts_with(['*', '•', '●'])
                                || title.ends_with(['*', '•', '●'])
                                || title.contains(" • ")
                        })
                }))
        {
            t.effect = Some(false);
            t.said = "I couldn't verify the save.".into();
        } else if self.chord == Chord::Save {
            desk.draft = saved_draft;
        }
        t
    }
}

fn filename(value: &str) -> Option<&str> {
    let name = understand::unquote(value.trim().trim_end_matches(['.', '?', '!'])).trim();
    (!name.is_empty() && !name.chars().any(char::is_control)).then_some(name)
}

/// The seat verified a new save dialog. Only that dialog can consume the
/// next answer. A title containing "Save" by itself never establishes this.
#[derive(Clone, Copy)]
pub(in crate::desktop::coordinator::desk) struct Dialog {
    window: u64,
    generation: u64,
    until: Instant,
}

impl Dialog {
    async fn observed(controls: &mut dyn Controls, owner: Shortcut) -> Option<Self> {
        let d = snapshot::get(controls).await?;
        let dialog = d.focused_window()?;
        let app = d.window(owner.id)?;
        (d.generation == owner.generation
            && dialog.id != owner.id
            && (d.referenced == Some(dialog.id)
                || !app.app_id.is_empty() && app.app_id == dialog.app_id))
            .then(|| Self {
                window: dialog.id,
                generation: d.generation,
                until: Instant::now() + HOLD,
            })
    }

    fn focused(self, d: &world::Desktop) -> bool {
        self.until > Instant::now()
            && self.generation == d.generation
            && Some(self.window) == d.focused
            && d.window(self.window).is_some()
    }

    pub(in crate::desktop::coordinator::desk) fn ready(self, d: &world::Desktop) -> bool {
        self.focused(d)
            && d.keyboard.is_some()
            && d.field.is_some_and(|f| {
                !f.protected && f.surface != 0 && f.window.or(d.focused) == Some(self.window)
            })
    }

    pub(in crate::desktop::coordinator::desk) fn answer(
        self,
        d: &world::Desktop,
        name: &str,
    ) -> Option<Plan> {
        if !self.ready(d) {
            return None;
        }
        let name = filename(name)?;
        let surface = d.keyboard?;
        let key = |chord, label| {
            let mut b = Bound::action(Operation::Activate, label, "", Evidence::Changed);
            b.binding = Some(Binding::Key(Shortcut {
                id: self.window,
                generation: self.generation,
                surface,
                chord,
            }));
            b
        };
        let mut plan = Plan::one(
            "replace the suggested file name",
            key(Chord::SelectAll, "Select all"),
        );
        let mut typing = Bound::action(Operation::Type, name, "", Evidence::Literal);
        typing.binding = Some(Binding::Name(self));
        plan.steps.push((typing, false));
        plan.names.push("submit the file name");
        plan.steps.push((key(Chord::Submit, "press Enter"), false));
        Some(plan)
    }

    pub(in crate::desktop::coordinator::desk) async fn with_name(
        self,
        controls: &mut dyn Controls,
        name: &str,
    ) -> Option<Plan> {
        // GTK may report the dialog before its text field has focus.
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let d = snapshot::get(controls).await?;
            if !self.focused(&d) || d.field.is_some_and(|f| f.protected) {
                return None;
            }
            if self.ready(&d) {
                return self.answer(&d, name);
            }
            if Instant::now() >= deadline {
                return None;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }
}
