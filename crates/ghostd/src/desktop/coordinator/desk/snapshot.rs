//! The session model is authoritative for windows, focus, and app identity.
//! Only the worker receives catalog ids, paths or URLs.
use super::*;
use world::{AppsAction, Desktop, Open, OpenTarget, Why};

pub(super) async fn get(controls: &mut dyn Controls) -> Option<Arc<Desktop>> {
    if let Some(snapshot) = controls.world() {
        return Some(snapshot);
    }
    match controls.seat(Request::Desktop).await {
        Some(SeatReply::Desktop(Some(world))) => Some(Arc::from(world)),
        _ => None,
    }
}

pub(super) fn view(snapshot: &Desktop) -> View {
    let windows = snapshot
        .windows
        .iter()
        .map(|w| seat::WindowInfo {
            id: w.id,
            output: w.output.unwrap_or_default(),
            focused: Some(w.id) == snapshot.focused,
            bounds: w.bounds,
            app_id: w.app_id.clone(),
            title: w.title.clone(),
        })
        .collect();
    let focused_field = snapshot
        .field
        .filter(|f| f.window.or(snapshot.focused) == snapshot.focused)
        .map(|field| seat::FieldRef {
            surface: field.surface,
            protected: field.protected,
        });
    View {
        view: snapshot.serial,
        frame_ns: snapshot.taken_ns,
        ready_ns: snapshot.taken_ns,
        windows,
        focused_field,
        ..View::default()
    }
}

// Object hints rank names. Only an explicit launch verb or a command
// specific to the visible application list can take a deterministic route.
fn request(words: &str) -> &str {
    let phrase = words.split_once(" so ").map_or(words, |(head, _)| head);
    ["could you ", "can you ", "please "]
        .iter()
        .find_map(|s| phrase.strip_prefix(s))
        .unwrap_or(phrase)
}

pub(super) fn launching(words: &str) -> bool {
    let command = request(words);
    [
        "open ",
        "launch ",
        "start ",
        "show me ",
        "show ",
        "bring up ",
        "fire up ",
        "run ",
        "list ",
    ]
    .iter()
    .any(|s| command.starts_with(s))
}

pub(super) fn object(words: &str) -> &str {
    let phrase = request(words);
    [
        "open ",
        "launch ",
        "start ",
        "show me ",
        "show ",
        "bring up ",
        "fire up ",
        "run ",
        "list ",
        "switch to ",
        "close ",
        "focus ",
    ]
    .iter()
    .find_map(|s| phrase.strip_prefix(s))
    .unwrap_or(phrase)
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Launch {
    Open(Open),
    List(AppsAction),
    ReadList,
}

/// A file browser and a list of installed applications are both plausible
/// readings of Finder. Give Jev both procedures with the full utterance.
/// The first is the reversible default if it can't distinguish them.
pub(super) fn catalog(d: &Desktop, words: &str) -> Vec<(&'static str, Launch)> {
    let finder = launching(words) && matches!(object(words), "the finder" | "finder");
    let apps = words
        .split_whitespace()
        .any(|s| matches!(s, "apps" | "applications"));
    let reading = apps && (words.starts_with("what ") || words.starts_with("read "))
        || d.launcher.is_some()
            && words.starts_with("read ")
            && words
                .split_whitespace()
                .any(|s| matches!(s, "them" | "list" | "names"));
    let mut options = Vec::new();
    if finder
        && let Some(id) = d
            .apps
            .files
            .clone()
            .or_else(|| d.app_candidates("finder").best)
    {
        options.push((
            "open Finder, the file manager for browsing folders",
            Launch::Open(Open {
                target: OpenTarget::App(id),
                new_window: false,
            }),
        ));
    }
    if finder || reading || launching(words) && d.app_candidates(object(words)).launcher {
        if reading {
            // A question explicitly asks for words. A visual list alone
            // cannot be its answer, even if it is already on screen.
            return vec![("read installed application names aloud", Launch::ReadList)];
        }
        options.push((
            "show the numbered application list on screen",
            Launch::List(AppsAction::Show(0)),
        ));
    }
    options
}

fn read_apps(d: &Desktop) -> String {
    if let Some(page) = &d.launcher {
        let names = page
            .shown
            .iter()
            .filter_map(|id| d.apps.get(id))
            .map(|a| a.name.as_str())
            .collect::<Vec<_>>();
        if !names.is_empty() {
            return format!(
                "Page {} of {}. {}.",
                page.page + 1,
                page.pages,
                names.join(", ")
            );
        }
    }
    let names = d
        .apps
        .entries
        .iter()
        .take(24)
        .map(|a| a.name.as_str())
        .collect::<Vec<_>>();
    match d.apps.entries.len() {
        0 => "I can't find any installed applications.".into(),
        n if n > names.len() => format!(
            "There are {n} applications. The first {} are {}.",
            names.len(),
            names.join(", ")
        ),
        _ => format!("{}.", names.join(", ")),
    }
}

impl Launch {
    pub fn resolve(
        snapshot: &Desktop,
        words: &str,
        app: &str,
        chosen: Option<&str>,
    ) -> Option<Self> {
        let phrase = normal(words);
        let name = object(&phrase);
        if let Some(launcher) = &snapshot.launcher {
            match phrase.as_str() {
                "next" | "next page" | "more applications" => {
                    return Some(Self::List(AppsAction::Next));
                }
                "previous" | "previous page" => return Some(Self::List(AppsAction::Previous)),
                "dismiss" | "close the launcher" | "hide applications" => {
                    return Some(Self::List(AppsAction::Hide));
                }
                _ => {}
            }
            if let Ok(n) = name.trim_start_matches("number ").parse::<u32>()
                && n > 0
                && n as usize <= launcher.shown.len()
            {
                return Some(Self::Open(Open {
                    target: OpenTarget::Listed(n),
                    new_window: false,
                }));
            }
        }
        if chosen.is_none() && !launching(&phrase) {
            return None;
        }
        let choice = snapshot.app_candidates(app);
        if choice.launcher {
            return Some(Self::List(AppsAction::Show(0)));
        }
        let target = if let Some(folder) = choice.folder {
            OpenTarget::Folder(folder.path)
        } else if let Some(site) = choice.site {
            OpenTarget::Site(site.url)
        } else {
            let entry = choice
                .candidates
                .iter()
                .find(|c| choice.best.as_ref() == Some(&c.desktop_id) && c.why != Why::SoundsLike)
                .or_else(|| {
                    choice
                        .candidates
                        .iter()
                        .find(|c| chosen == Some(c.desktop_id.as_str()))
                })?;
            OpenTarget::App(entry.desktop_id.clone())
        };
        Some(Self::Open(Open {
            target,
            new_window: phrase.contains("new window") || phrase.contains("another window"),
        }))
    }

    pub async fn dispatch(self, controls: &mut dyn Controls, mut t: Trace) -> Trace {
        t.kind = "open";
        let request = match self {
            Self::Open(open) => Request::Open(open),
            Self::List(action) => {
                t.kind = "applications";
                Request::Apps(action)
            }
            Self::ReadList => {
                t.kind = "read";
                if let Some(d) = get(controls).await {
                    t.view_ns = d.taken_ns;
                    t.outcome = Some(Outcome::Verified);
                    t.said = read_apps(&d);
                } else {
                    t.outcome = Some(Outcome::Unavailable);
                    t.said = "I can't read the application list.".into();
                }
                return t;
            }
        };
        let Ok(done) = act(controls, request).await else {
            return journal::blocked(t);
        };
        t.record(&done);
        if done.reason == Some(seat::Reason::NoPage) {
            // The compositor anchors the note to the window in front.
            // This open has ended, even if it revealed a browser dialog.
            t.effect = Some(false);
            t.said = seat::Reason::NoPage.spoken();
            return t;
        }
        t.said = match done.outcome {
            Outcome::Verified => "Opened.".into(),
            Outcome::Uncertain | Outcome::Unverified => "I couldn't confirm that it opened.".into(),
            _ => done
                .reason
                .map(|r| r.spoken())
                .unwrap_or_else(|| "I couldn't open that.".into()),
        };
        t
    }
}

#[derive(Clone)]
pub(super) enum Binding {
    BrowserControl(u64, u64),
    TerminalLine,
    Demo,
    RunDemo,
    PlanTurn,
    Meeting(meeting::Part),
    Reschedule,
    Thread(usize),
    Address,
    Replace(String),
    NewDocument,
    EditorText,
    Pi(usize),
    Key(intent::keys::Shortcut),
    Name(intent::keys::Dialog),
    SaveName(intent::keys::Dialog, String),
    Window(u64),
    Pair(u64, u64),
    Launch(Launch),
}

pub(super) fn best(choice: &world::WindowChoice) -> Option<u64> {
    choice.best.filter(|id| {
        choice
            .candidates
            .iter()
            .any(|w| w.id == *id && w.why != Why::SoundsLike)
    })
}
