//! Candidate selection and bounded state for a single observation.
use super::*;

// A name that sounds similar only widens the menu. The spoken words
// and the control's own caption both remain unchanged.
use world::sounds_like as sound;

pub(super) fn rank(heard: &str, label: &str) -> usize {
    let name = normal(label);
    if name.is_empty() {
        return 0;
    }
    if format!(" {heard} ").contains(&format!(" {name} ")) {
        return 1000 + name.len();
    }
    // A multiword name can be heard phonetically and lose its final
    // plural. Keep it on the shortlist alongside literal word matches.
    if name.contains(' ') && sound(name.trim_end_matches('s')) == sound(heard.trim_end_matches('s'))
    {
        return 64;
    }
    name.split_whitespace()
        .filter(|s| s.len() > 1)
        .map(|s| {
            let key = sound(s);
            heard
                .split_whitespace()
                .map(|w| {
                    if s == w {
                        32
                    } else if w.len() >= 3 && (s.starts_with(w) || w.starts_with(s)) {
                        8
                    } else if key.len() >= 2 && key == sound(w) {
                        2
                    } else {
                        0
                    }
                })
                .max()
                .unwrap_or_default()
        })
        .sum()
}

pub(super) struct Picture<'a> {
    pub(super) controls: Vec<&'a seat::Label>,
    pub(super) windows: Vec<&'a seat::WindowInfo>,
    pub(super) apps: world::AppChoice,
    referenced: Option<u64>,
}

impl<'a> Picture<'a> {
    pub(super) fn new(
        view: &'a View,
        desktop: Option<&world::Desktop>,
        menu: &Menu<'_>,
        draft: bool,
    ) -> Self {
        let words = menu.words;
        let heard = normal(words);
        let front = locate::in_front(&view.windows);
        let mut controls = view
            .labels
            .iter()
            .filter(|l| {
                !l.words.trim().is_empty()
                    && l.words.len() <= 128
                    && l.number != 0
                    && (!draft || is_submission(&l.words) || rank(&heard, &l.words) >= 1000)
                    && front.is_none_or(|w| {
                        view.controls
                            .iter()
                            .find(|c| c.number == l.number)
                            .and_then(|c| c.window)
                            .is_none_or(|id| w.id == id)
                    })
            })
            .collect::<Vec<_>>();
        controls.sort_by_cached_key(|l| {
            std::cmp::Reverse((
                rank(&heard, &l.words),
                view.controls
                    .iter()
                    .any(|c| c.number == l.number && c.boxed),
            ))
        });
        controls.truncate(16);
        let mut windows = view
            .windows
            .iter()
            .filter(|w| w.id != 0)
            .collect::<Vec<_>>();
        windows.sort_by_cached_key(|w| {
            std::cmp::Reverse((
                rank(&heard, &w.title).max(rank(&heard, &w.app_id)),
                w.focused,
            ))
        });
        let mut apps = world::AppChoice::default();
        if let Some(d) = desktop {
            let object = snapshot::object(&heard);
            let phrase = menu
                .plans
                .first()
                .and_then(|p| p.steps.first())
                .filter(|(b, _)| matches!(b.op, Operation::Window | Operation::Pair))
                .map_or(object, |(b, _)| b.target.as_str());
            let ranked = d.window_candidates(phrase);
            windows.sort_by_key(|w| {
                ranked
                    .candidates
                    .iter()
                    .position(|c| c.id == w.id)
                    .unwrap_or(usize::MAX)
            });
            apps = d.app_candidates(object);
        }
        windows.truncate(world::CANDIDATES);
        Self {
            controls,
            windows,
            apps,
            referenced: desktop.and_then(|d| d.referenced),
        }
    }

    /// The engine may disambiguate a weak name, but an unqualified
    /// shared suffix alone cannot authorize a drag to one of several
    /// visible destinations. A unique whole word outranks a prefix.
    pub(super) fn endpoint(&self, phrase: &str, chosen: Option<&str>) -> Option<String> {
        let word = normal(phrase);
        // A column name can also occur in a separate action such as
        // “Archive all Done”. Only the full heading is an exact match.
        let mut exact = self.controls.iter().filter(|l| normal(&l.words) == word);
        if let Some(first) = exact.next() {
            return exact.next().is_none().then(|| first.words.clone());
        }
        let mut named = self
            .controls
            .iter()
            .map(|l| l.words.as_str())
            .filter(|s| format!(" {} ", normal(s)).contains(&format!(" {word} ")));
        let first = named.next();
        if named.next().is_some() {
            return None;
        }
        // Gesture targets can also be passive rows in the focused view.
        // Keep the original span for that lookup if no control matched it.
        Some(first.or(chosen).unwrap_or(phrase).to_owned())
    }

    pub(super) fn named_pair(&self, words: &str) -> Option<(&str, &str)> {
        let heard = format!(" {} ", normal(words));
        let mut names = self
            .windows
            .iter()
            .filter_map(|w| {
                [&w.title, &w.app_id]
                    .into_iter()
                    .filter(|s| !s.trim().is_empty())
                    .find_map(|s| {
                        heard
                            .find(&format!(" {} ", normal(s)))
                            .map(|at| (at, s.as_str()))
                    })
            })
            .collect::<Vec<_>>();
        names.sort_by_key(|(at, _)| *at);
        match names.as_slice() {
            [(a, left), (b, right)] if a != b => Some((left, right)),
            _ => None,
        }
    }

    pub(super) fn state(&self, menu: &Menu<'_>, view: &View, pending: Option<&str>) -> Value {
        let described = describe::candidates(view, menu.words);
        let controls = self
            .controls
            .iter()
            .enumerate()
            .map(|(i, l)| {
                let mut label = json!({"number":i+1,"label":l.words});
                if let Some(d) = described.iter().find(|d| d.number == l.number) {
                    label["kind"] = json!(d.kind);
                    if !d.colour.is_empty() {
                        label["colour"] = json!(d.colour)
                    }
                    if !d.position.is_empty() {
                        label["position"] = json!(d.position)
                    }
                }
                label
            })
            .collect::<Vec<_>>();
        let windows = self
            .windows
            .iter()
            .enumerate()
            .map(|(i, w)| {
                json!({
                    "number":i+1,"app":w.app_id.chars().take(64).collect::<String>(),
                    "title":w.title.chars().take(96).collect::<String>(),"focused":w.focused,"referenced":Some(w.id)==self.referenced,"output":w.output
                })
            })
            .collect::<Vec<_>>();
        let apps = self
            .apps.candidates
            .iter()
            .enumerate()
            .map(|(i, app)| json!({"number":i+1,"name":app.name,"kind":app.generic_name,"running":!app.windows.is_empty()}))
            .collect::<Vec<_>>();
        let plans = menu
            .plans
            .iter()
            .enumerate()
            .map(|(i, p)| json!({"number":i+1,"skill":p.names.join(" then "), "limits":p.limits}))
            .collect::<Vec<_>>();
        let mut words = menu.words.to_owned();
        // Private text slots stay on the seat. The plan and surrounding
        // command still tell Jev where a literal belongs in the sequence.
        for (step, _) in menu.plans.iter().flat_map(|p| &p.steps) {
            if step.op == Operation::Type && !step.target.is_empty() {
                words = words.replace(&step.target, "[literal]");
            } else if matches!(step.binding, Some(Binding::Key(_))) && !step.destination.is_empty()
            {
                words = words.replace(&step.destination, "[literal]");
            }
        }
        let mut state = json!({"words":words,"plans":plans,"candidates":controls,"windows":windows,"apps":apps,"pending":pending,"dialog":locate::in_front(&view.windows).is_some()});
        if menu.catalog {
            state["catalog"] = json!(true);
            if let Some((_, purpose)) = normal(menu.words).split_once(" so ") {
                state["purpose"] = json!(purpose);
            }
        }
        if let Some(tail) = &menu.after_save {
            state["after_save"] = json!(tail);
        }
        state
    }
}
