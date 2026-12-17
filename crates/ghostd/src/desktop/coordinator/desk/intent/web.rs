//! Only the person's own words supply the domain or search terms. Keep
//! punctuation until after lookup so a written dot survives tokenization.
use super::*;
use std::sync::LazyLock;
use world::{Open, OpenTarget};

fn open(what: &str, target: OpenTarget) -> Bound {
    let mut b = Bound::action(Operation::Launch, what, "", Evidence::Changed);
    b.binding = Some(Binding::Launch(Launch::Open(Open {
        target,
        new_window: false,
    })));
    b
}

pub(super) fn proposal(d: &world::Desktop, words: &str) -> Option<Plan> {
    static SEARCH: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"(?i)^(?:(?:please|can you|could you|let['’]s) )?(?:search (?:the web )?for|look up|google) (.+)$").unwrap()
    });
    static SITE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"(?i)^(?:(?:please|can you|could you) )?(?:(open (?:my |the )?(?:web )?browser)(?:[.,] *| (?:and |then )+)(?:and )?(?:then )?)?(?:go to|visit|open) ([a-z0-9-]+(?:(?:\.| dot )[a-z0-9-]+)+)(?:(?:[.,] *| (?:and |then )+)(?:and )?(?:then )?search for .+)?$").unwrap()
    });
    let words = words.trim().trim_end_matches(['.', '?', '!']);
    if let Some(parts) = SEARCH.captures(words) {
        let query = parts.get(1)?.as_str().trim();
        if query.is_empty() || query.chars().any(char::is_control) || understand::compound(words) {
            return None;
        }
        return Some(Plan::one(
            "search the web for the spoken words",
            open(query, OpenTarget::Search(query.into())),
        ));
    }
    let parts = SITE.captures(words)?;
    let address = parts.get(2)?.as_str();
    let site = d.app_candidates(address).site?;
    let visit = open(address, OpenTarget::Site(site.url));
    // A follow-up search on that page is a page interaction. Never
    // redirect it to the default web search provider.
    if parts.get(1).is_some() {
        let browser = d.apps.in_role("browser")?;
        let mut p = Plan::one(
            "open the browser",
            open("browser", OpenTarget::App(browser.desktop_id.clone())),
        );
        p.names.push("go to the named site");
        p.steps.push((visit, false));
        Some(p)
    } else {
        Some(Plan::one("go to the named site", visit))
    }
}
