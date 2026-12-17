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
        regex::Regex::new(r"(?i)^(?:(?:please|can you|could you|let['’]s) )?(?:open (?:my |the |our )?(?:web )?browser[., ]+(?:and )?(?:then )?(?:let['’]s )?)?(?:search (?:the web )?for|look up|google) (.+)$").unwrap()
    });
    static SITE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"(?i)^(?:(?:please|can you|could you) )?(?:(open (?:my |the )?(?:web )?browser)(?:[.,] *| (?:and |then )+)(?:and )?(?:then )?)?(?:go to|visit|open) ([a-z0-9-]+(?:(?:\.| dot )[a-z0-9-]+)+)(?:(?:[.,] *| (?:and |then )+)(?:and )?(?:then )?search for .+)?$").unwrap()
    });
    let words = words.trim().trim_end_matches(['.', '?', '!']);
    if let Some(parts) = SEARCH.captures(words) {
        let query = parts.get(1)?.as_str().trim();
        if query.is_empty() || query.chars().any(char::is_control) || understand::compound(query) {
            return None;
        }
        return Some(Plan::one(
            "search the web for the spoken words",
            open(query, OpenTarget::Search(query.into())),
        ));
    }
    // A page belongs to the browser even when someone has brought a
    // different application forward in the meantime. Reinspect after focus.
    static NAVIGATE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
            r"(?i)^(?:please )?(?:head over to|navigate to|go to) (?:the )?([\w -]+?)(?: page)?$",
        )
        .unwrap()
    });
    let tab = super::super::super::skills::offers(words)
        .into_iter()
        .find(|c| {
            c.skill
                .steps
                .iter()
                .any(|b| b.target.ends_with(" (New Tab)"))
        });
    let label = tab.map(|c| c.expand(&c.skill.steps[0].target)).or_else(|| {
        let name = NAVIGATE.captures(words)?.get(1)?.as_str();
        (!understand::compound(name)
            && name.split_whitespace().count() <= 6
            && !name.to_ascii_lowercase().contains(" dot "))
        .then(|| name.to_owned())
    });
    if let Some(label) = label
        && consequence(&label).is_none()
        && let Some(id) = snapshot::best(&d.window_candidates("browser"))
    {
        let mut visit = Bound::action(Operation::Activate, &label, "", Evidence::Changed);
        visit.binding = Some(Binding::BrowserControl(d.generation, id));
        let mut plan = Plan::one("follow the named browser control", visit);
        if d.focused != Some(id) {
            let mut focus = Bound::action(Operation::Window, "browser", "front", Evidence::Focused);
            focus.binding = Some(Binding::Window(id));
            plan.steps.insert(0, (focus, true));
        }
        return Some(plan);
    }
    let parts = SITE.captures(words)?;
    let address = parts.get(2)?.as_str();
    let site = d.app_candidates(address).site?;
    let visit = open(address, OpenTarget::Site(site.url));
    // The seat opens a URL in the role browser, including when it is
    // closed. Launching it separately races first-run and opens a spare tab.
    Some(Plan::one("go to the named site", visit))
}

/// A recognizer can end a sentence at the dot of a spoken domain.
/// Only explicit web navigation can open this menu. The host is copied
/// from speech and the decision can only select a catalogued suffix.
fn split_domain(words: &str) -> Option<(&str, &str)> {
    static SPLIT: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"(?i)^(?:(?:please|can you|could you) )?(?:open (?:my |the )?(?:web )?browser[., ]+(?:and )?(?:then )?)?(?:go to|visit) ([a-z0-9][a-z0-9-]{0,62})\.\s+([a-z]{2,8})(?:[., ]+(?:and )?(?:then )?search for .+)?[.?!]*$").unwrap()
    });
    let parts = SPLIT.captures(words)?;
    Some((parts.get(1)?.as_str(), parts.get(2)?.as_str()))
}

pub(super) async fn spoken_site(desk: &Desk, d: &world::Desktop, words: &str) -> Option<Plan> {
    let (host, suffix) = split_domain(words)?;
    // Only widen the candidate list by sound. A recognizer can render a
    // short suffix with an extra consonant. Its first and last sounds
    // still identify plausible candidates, never authorize navigation.
    let sound = world::sounds_like(suffix);
    let mut options = json!({"none":"Decline navigation. The words after the break are unrelated or start a new command."});
    for ending in ["com", "org", "net"] {
        let key = world::sounds_like(ending);
        if sound == key
            || (sound.chars().next() == key.chars().next()
                && sound.chars().last() == key.chars().last()
                && sound.len().abs_diff(key.len()) <= 1)
        {
            options[ending] = json!(format!(
                "Navigate to {host}.{ending}. A spoken web domain with a short phonetic match on both ends of its suffix."
            ));
        }
    }
    if options.as_object()?.len() == 1 {
        return None;
    }
    let make = || desk.observation(d.serial, u64::MAX);
    let suffix = make().select(desk.jev.as_deref()?,
        json!({"words":words,"site_name":host,"heard_suffix":suffix,"context":"a spoken website address split at the dot"}),
        "suffix",
        "Which offered website is the destination of the navigation request? The dot can produce a new sentence and suffix sounds can be transcribed as ordinary words. Use the offered website if the speaker continues with a search on that site. Choose none if the second sentence is a separate command.",
        options,make).await?;
    if suffix == "none" {
        return None;
    }
    let address = format!("{}.{}", host.to_ascii_lowercase(), suffix);
    let site = d.app_candidates(&address).site?;
    Some(Plan::one(
        "go to the named site",
        open(&address, OpenTarget::Site(site.url)),
    ))
}

#[test]
fn only_a_spoken_address_can_offer_a_suffix() {
    for (words, parts) in [
        (
            "Open my browser, go to Nike. Calm, search for some red shoe. News.",
            Some(("Nike", "Calm")),
        ),
        ("Visit Example. Org.", Some(("Example", "Org"))),
        ("Go to example.org", None),
        ("Go to Example. Delete a file.", None),
        ("Type go to Example. Org.", None),
        ("Open Example. Org.", None),
    ] {
        assert_eq!(split_domain(words), parts, "{words}");
    }
}

#[tokio::test]
#[ignore = "live Jev, fixture speech only"]
async fn spoken_addresses_from_fixture_speech() {
    let client = decide::client(Some(&std::env::var("TYPESAFE_API_KEY").unwrap()), None).unwrap();
    let desk = Desk::new(Some(client.into()));
    let d = world::Desktop::default();
    for (words, url) in [
        (
            "Open my browser, go to Nike. Calm, search for some red shoe. News.",
            Some("nike.com"),
        ),
        ("Go to Example. Org.", Some("example.org")),
        ("Go to Example. Stop.", None),
    ] {
        let plan = spoken_site(&desk, &d, words).await;
        assert_eq!(
            plan.as_ref().map(|p| p.steps[0].0.target.as_str()),
            url,
            "{words}"
        );
    }
}
