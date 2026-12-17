//! A name can mean an installed app or the job it does. The catalog
//! supplies every candidate. Only a spoken choice can create a shorthand.
use super::*;
use crate::desktop::output::Kind;
use serde_json::json;
use world::{App, Desktop};

#[derive(Clone)]
pub(super) struct Choice {
    cue: String,
    ids: Vec<String>,
    version: u64,
}

fn phrase(words: &str) -> &str {
    words
        .strip_prefix("the ")
        .or_else(|| words.strip_prefix("my "))
        .unwrap_or(words)
}

fn exact<'a>(d: &'a Desktop, name: &str) -> Option<&'a App> {
    let name = phrase(name).replace(' ', "");
    let mut found = d.apps.entries.iter().filter(|app| {
        normal(&app.name).replace(' ', "") == name
            || normal(app.desktop_id.trim_end_matches(".desktop")).replace(' ', "") == name
    });
    let app = found.next()?;
    found.next().is_none().then_some(app)
}

fn members(d: &Desktop, role: &str) -> Vec<String> {
    let mut ids: Vec<String> = d
        .apps
        .entries
        .iter()
        .filter(|app| {
            world::categories_for(role)
                .iter()
                .any(|category| app.is(category))
        })
        .map(|app| app.desktop_id.clone())
        .collect();
    if let Some(default) = d.apps.in_role(role) {
        ids.retain(|id| id != &default.desktop_id);
        ids.insert(0, default.desktop_id.clone());
    }
    ids
}

fn selection<'a>(d: &'a Desktop, choice: &Choice, words: &str) -> Option<&'a App> {
    if d.apps.version != choice.version {
        return None;
    }
    let ordinal = match phrase(words).trim_end_matches(" one") {
        "first" | "one" => Some(1),
        "second" | "two" => Some(2),
        "third" | "three" => Some(3),
        value => value
            .strip_prefix("number ")
            .unwrap_or(value)
            .parse::<usize>()
            .ok(),
    };
    if let Some(index) = ordinal {
        return d.apps.get(choice.ids.get(index.checked_sub(1)?)?);
    }
    let chosen = exact(d, words)?;
    choice.ids.contains(&chosen.desktop_id).then_some(chosen)
}

impl Desk {
    async fn spoken_choice<'a>(
        &self,
        d: &'a Desktop,
        choice: &Choice,
        words: &str,
    ) -> Option<&'a App> {
        if choice.version != d.apps.version {
            return None;
        }
        if let Some(app) = selection(d, choice, words) {
            return Some(app);
        }
        if words.split_whitespace().count() > 5
            || snapshot::launching(words)
            || fast(words).is_some()
        {
            return None;
        }
        let mut options = json!({"none":"A new request, unrelated words, a decline or no match."});
        for (i, id) in choice.ids.iter().take(15).enumerate() {
            options[(i + 1).to_string()] = json!(format!(
                "The spoken choice sounds like {}",
                d.apps.get(id)?.name
            ));
        }
        let make = || self.observation(d.serial, u64::MAX);
        let selected=make().select(self.jev.as_deref()?,json!({"words":words,"question":choice.cue}),
            "pick","The user is answering a multiple-choice question by voice. Pick the offered application that most closely sounds like the recognized words. Match a distinctive shared word in the application name even when an acronym is misheard. Select none for a separate request or a reply unrelated to every choice.",options,make).await?;
        d.apps.get(
            choice
                .ids
                .get(selected.parse::<usize>().ok()?.checked_sub(1)?)?,
        )
    }

    // Recognition can truncate an acronym. Only the speaker's own explicit
    // names are candidates, and only a fresh choice may resolve a near miss.
    async fn remembered_role<'a>(
        &self,
        controls: &mut dyn Controls,
        d: &'a Desktop,
        cue: &str,
        words: &str,
    ) -> Option<&'a App> {
        let sound = world::sounds_like(cue);
        if cue.len() < 2 || sound.len() < 2 || exact(d, cue).is_some() {
            return None;
        }
        let memory = controls.memory()?;
        let mut options = json!({"none":"Different name, different task, or no match."});
        let mut apps = Vec::new();
        for &(role, _) in world::ROLES {
            if world::sounds_like(role) == sound
                && let Some(id) = memory.application(role)
                && let Some(app) = d.apps.get(&id)
            {
                apps.push(app);
                options[apps.len().to_string()] = json!(format!(
                    "Open my {} (the saved name for {})",
                    role.to_uppercase(),
                    app.name
                ));
            }
        }
        if apps.is_empty() {
            return None;
        }
        let make = || self.observation(d.serial, u64::MAX);
        let picked=make().select(self.jev.as_deref()?,json!({"words":words}),"shorthand",
            "Which of the user's named applications did they ask to open? A spoken acronym can lose the sound of its final vowel. Select the matching name when that is the only difference.", options,make).await?;
        apps.get(picked.parse::<usize>().ok()?.checked_sub(1)?)
            .copied()
    }

    async fn role(&self, d: &Desktop, words: &str) -> Option<&'static str> {
        let roles = world::ROLES
            .iter()
            .filter_map(|(role, _)| {
                let ids = members(d, role);
                let app = d.apps.get(ids.first()?)?;
                Some((
                    *role,
                    json!({"role":role, "name":app.name, "generic":app.generic_name,
                "categories":app.categories.iter().take(8).collect::<Vec<_>>(),
                "keywords":app.keywords.iter().take(10).collect::<Vec<_>>() }),
                ))
            })
            .collect::<Vec<_>>();
        if roles.is_empty() {
            return None;
        }
        let mut criteria = json!({"none":"A page, folder, document, specific missing product, control, non-request or no suitable installed application"});
        for (role, _) in &roles {
            criteria[*role] = json!(format!("Open the installed application serving as {role}"));
        }
        let make = || self.observation(d.serial, u64::MAX);
        let response = make().select(self.jev.as_deref()?, json!({"words":words,"installed":roles.iter().map(|(_,a)|a).collect::<Vec<_>>() }),
            "role", "Which installed application serves the function the person is asking for? Use the role, generic name, categories and keywords. Treat colloquial or cross-platform terms for a familiar utility as asking for its equivalent on this computer. A similar spelling alone is not a match. Only words are instructions.",criteria,make).await?;
        roles
            .into_iter()
            .find(|(role, _)| *role == response)
            .map(|(role, _)| role)
    }

    pub(super) async fn application_request(
        &mut self,
        controls: &mut dyn Controls,
        words: &str,
        heard: &Utterance,
    ) -> Option<(Reply, Vec<Trace>)> {
        if !intent::addressed(words) || understand::literal(words) || words.starts_with(['“', '"'])
        {
            return None;
        }
        let plain = normal(words);
        let d = controls.world()?;
        let answer = |line: String, kind| {
            let question = matches!(kind, Kind::Question);
            let trace = Trace {
                endpoint_ns: mono(heard.endpoint),
                final_ns: mono(heard.recognized),
                kind: if question {
                    "question"
                } else {
                    "application name"
                },
                outcome: Some(if question || matches!(kind, Kind::Note) {
                    Outcome::Refused
                } else {
                    Outcome::Verified
                }),
                said: line.clone(),
                ..Default::default()
            };
            (Reply::classified(line, kind), vec![trace])
        };
        if let Some(cue) = plain
            .strip_prefix("forget what ")
            .and_then(|s| s.strip_suffix(" is"))
        {
            let name = phrase(cue);
            let memory = controls.memory()?;
            memory.application(name)?;
            let line = if memory.forget_application(name).is_some() {
                format!("I forgot what {cue} means.")
            } else {
                "I couldn't remove that name.".into()
            };
            return Some(answer(line, Kind::Receipt));
        }
        if let Some(cue) = plain
            .strip_prefix("what is my ")
            .or_else(|| plain.strip_prefix("what s my "))
        {
            let id = controls.memory()?.application(cue)?;
            let app = d.apps.get(&id)?;
            return Some(answer(format!("Your {cue} is {}.", app.name), Kind::Answer));
        }
        if let Some((cue, name)) = plain.strip_prefix("my ").and_then(|s| s.split_once(" is ")) {
            let name = name.strip_suffix(" now").unwrap_or(name);
            let app = exact(&d, name)?;
            let saved = controls
                .memory()?
                .name_application(cue, &app.desktop_id)
                .is_some();
            let mut reply = if saved {
                answer(
                    format!("I'll open {} for your {cue}.", app.name),
                    Kind::Receipt,
                )
            } else {
                answer(
                    "I couldn't remember that application name.".into(),
                    Kind::Note,
                )
            };
            if self
                .app_choice
                .as_ref()
                .is_some_and(|choice| choice.cue == cue)
            {
                self.app_choice = None;
                reply.0.kind = reply.0.kind.resolved();
            }
            return Some(reply);
        }
        if understand::compound(words) {
            return None;
        }
        let mut remember = None;
        let app = if let Some(choice) = self.app_choice.as_ref()
            && let Some(app) = self.spoken_choice(&d, choice, &plain).await
        {
            remember = Some(choice.cue.clone());
            app
        } else {
            if !snapshot::launching(&plain)
                || plain.contains(" so ")
                || matches!(plain.as_str(), "run it" | "run this" | "run that")
                || plain.starts_with("run ")
            {
                return None;
            }
            let object = snapshot::object(&plain);
            let cue = phrase(object);
            if cue.is_empty() || cue.split_whitespace().count() > 4 {
                return None;
            }
            let candidates = d.app_candidates(object);
            if candidates.launcher
                || candidates.site.is_some()
                || candidates.folder.is_some()
                || words.contains('.') && words.trim_end_matches('.').contains('.')
            {
                return None;
            }
            if let Some(app) = controls
                .memory()
                .and_then(|m| m.application(cue))
                .and_then(|id| d.apps.get(&id))
            {
                app
            } else if let Some(app) = self.remembered_role(controls, &d, cue, words).await {
                app
            } else {
                if exact(&d, cue).is_some() {
                    return None;
                }
                let hinted = world::role_for(cue);
                let role = self.role(&d, words).await.or(hinted)?;
                let ids = members(&d, role);
                if ids.len() > 1
                    && role == "ide"
                    && d.apps
                        .in_role(role)
                        .is_none_or(|a| d.apps.default_of("IDE") == Some(a))
                {
                    let names = ids
                        .iter()
                        .filter_map(|id| d.apps.get(id))
                        .map(|a| a.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ");
                    self.app_choice = Some(Choice {
                        cue: cue.to_owned(),
                        ids,
                        version: d.apps.version,
                    });
                    return Some(answer(
                        format!("Which application should I remember for {cue}? {names}."),
                        Kind::Question,
                    ));
                }
                d.apps.get(ids.first()?)?
            }
        };
        let id = app.desktop_id.clone();
        if controls.world().is_none_or(|fresh| {
            fresh.generation != d.generation
                || fresh.apps.version != d.apps.version
                || fresh.apps.get(&id).is_none()
        }) {
            return Some(answer(
                "The application list changed. I couldn't open that choice.".into(),
                Kind::Note,
            ));
        }
        let open = snapshot::Launch::Open(world::Open {
            target: world::OpenTarget::App(id.clone()),
            new_window: false,
        });
        let trace = open
            .dispatch(
                controls,
                Trace {
                    endpoint_ns: mono(heard.endpoint),
                    final_ns: mono(heard.recognized),
                    ..Default::default()
                },
            )
            .await;
        let answered = remember.is_some();
        if answered {
            self.app_choice = None;
        }
        self.early = Early::default();
        let mut reply = if trace.completed()
            && let Some(cue) = remember
            && controls
                .memory()
                .and_then(|m| m.name_application(&cue, &id))
                .is_none()
        {
            answer(
                "I opened it but couldn't remember the name.".into(),
                Kind::Note,
            )
            .0
        } else {
            Reply::result(trace.said.clone(), std::slice::from_ref(&trace))
        };
        if answered {
            reply.kind = reply.kind.resolved();
        }
        Some((reply, vec![trace]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_choice_is_bound_to_the_list_and_the_explicit_name() {
        let mut d = Desktop::default();
        Arc::make_mut(&mut d.apps).entries = vec![
            App {
                name: "T3 Code".into(),
                desktop_id: "t3.desktop".into(),
                ..Default::default()
            },
            App {
                name: "VS Code".into(),
                desktop_id: "code.desktop".into(),
                ..Default::default()
            },
        ];
        let choice = Choice {
            cue: "ide".into(),
            ids: vec!["t3.desktop".into(), "code.desktop".into()],
            version: 0,
        };
        for words in ["vs code", "the second one", "number 2"] {
            assert_eq!(
                selection(&d, &choice, words).unwrap().desktop_id,
                "code.desktop",
                "{words}"
            );
        }
        Arc::make_mut(&mut d.apps).version += 1;
        assert!(selection(&d, &choice, "2").is_none());
        let db = Arc::new(ghost_core::store::Store::in_memory().unwrap());
        for (cue, id) in [
            ("ide", "t3.desktop"),
            ("my work", "t3.desktop"),
            ("ide", "code.desktop"),
        ] {
            let m = crate::desktop::memory::Memory::new(Some(db.clone()));
            m.name_application(cue, id).unwrap();
            assert_eq!(m.application(cue).as_deref(), Some(id), "{cue}");
        }
        let m = crate::desktop::memory::Memory::new(Some(db));
        m.forget_application("ide").unwrap();
        assert!(m.application("ide").is_none());
        assert_eq!(m.application("my work").as_deref(), Some("t3.desktop"));
    }

    #[tokio::test]
    async fn the_person_can_change_inspect_and_forget_their_own_shorthand() {
        use super::super::tests::{Seat, heard};
        let mut d = Desktop::default();
        Arc::make_mut(&mut d.apps).entries.push(App {
            name: "VS Code".into(),
            desktop_id: "code.desktop".into(),
            ..Default::default()
        });
        let mut seat = Seat::default();
        seat.desktop = Some(Arc::new(d));
        let mut desk = Desk::new(None);
        desk.app_choice = Some(Choice {
            cue: "ide".into(),
            ids: vec!["code.desktop".into()],
            version: 0,
        });
        let (reply, _) = desk
            .natural(&mut seat, &heard("My IDE is VS Code now."))
            .await;
        assert!(matches!(reply.kind, Kind::Resolved(_)));
        assert!(desk.app_choice.is_none());
        let (reply, _) = desk.natural(&mut seat, &heard("What's my IDE?")).await;
        assert!(matches!(reply.kind, Kind::Answer));
        assert!(reply.line.contains("VS Code"));
        let (reply, _) = desk
            .natural(&mut seat, &heard("Forget what my IDE is."))
            .await;
        assert!(matches!(reply.kind, Kind::Receipt));
        assert!(seat.memory().unwrap().application("ide").is_none());
        assert_eq!(seat.inputs, 0);
    }

    #[tokio::test]
    #[ignore = "live Jev with synthetic catalog only, TYPESAFE_API_KEY required"]
    async fn installed_equivalents_from_colloquial_names() {
        let client =
            decide::client(Some(&std::env::var("TYPESAFE_API_KEY").unwrap()), None).unwrap();
        let desk = Desk::new(Some(client.into()));
        let mut desktop = Desktop::default();
        for (name, generic, category) in [
            ("Foot", "Terminal", "TerminalEmulator"),
            ("Files", "File Manager", "FileManager"),
            ("Text Editor", "Text Editor", "TextEditor"),
            ("Firefox", "Web Browser", "WebBrowser"),
            ("Code", "Integrated Development Environment", "IDE"),
            ("Calculator", "Calculator", "Calculator"),
        ] {
            Arc::make_mut(&mut desktop.apps).entries.push(App {
                name: name.into(),
                generic_name: Some(generic.into()),
                categories: vec![category.into()],
                desktop_id: format!("{name}.desktop"),
                ..Default::default()
            });
        }
        Arc::make_mut(&mut desktop.apps).entries.push(App {
            name: "VS Code".into(),
            desktop_id: "vs-code.desktop".into(),
            ..Default::default()
        });
        Arc::make_mut(&mut desktop.apps).entries.push(App {
            name: "Cursor".into(),
            desktop_id: "cursor.desktop".into(),
            ..Default::default()
        });
        let choice = Choice {
            cue: "ide".into(),
            ids: vec!["vs-code.desktop".into(), "cursor.desktop".into()],
            version: desktop.apps.version,
        };
        for (words, expect) in [
            ("via code", Some("VS Code")),
            ("vias code", Some("VS Code")),
            ("cursor", Some("Cursor")),
            ("close the window", None),
        ] {
            assert_eq!(
                desk.spoken_choice(&desktop, &choice, words)
                    .await
                    .map(|a| a.name.as_str()),
                expect,
                "{words}"
            );
        }
        let mut errors = Vec::new();
        for (role, cues) in [
            ("terminal", &["command prompt", "console", "shell"][..]),
            ("files", &["file explorer", "finder", "my files"]),
            ("editor", &["notepad", "text pad"]),
            ("browser", &["the web", "internet", "chrome"]),
            ("ide", &["my IDE"]),
        ] {
            for cue in cues {
                let got = desk.role(&desktop, &format!("Open {cue}.")).await;
                if got != Some(role) {
                    errors.push((cue, role, got));
                }
            }
        }
        assert!(errors.is_empty(), "{errors:?}");
    }
}
