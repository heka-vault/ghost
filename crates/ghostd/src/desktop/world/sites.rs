//! Websites and web apps by the name a person says ("open Grok"), opened
//! in the default browser when no installed application answers to the
//! name. A short built-in list, extended or overridden by the operator's
//! own file `~/.config/ghost/desktop-sites.json`:
//!
//! ```json
//! { "grok": "https://grok.com", "the tracker": "https://example.com/board" }
//! ```
//!
//! A name maps to one `https://` address. Nothing here is learned.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Site {
    pub name: String,
    pub url: String,
}

/// Built in, lower case. The operator's file may add or replace any.
const BUILT_IN: &[(&str, &str)] = &[
    ("grok", "https://grok.com"),
    ("chatgpt", "https://chatgpt.com"),
    ("chat gpt", "https://chatgpt.com"),
    ("claude", "https://claude.ai"),
    ("gemini", "https://gemini.google.com"),
    ("perplexity", "https://www.perplexity.ai"),
    ("gmail", "https://mail.google.com"),
    ("google", "https://www.google.com"),
    ("google calendar", "https://calendar.google.com"),
    ("google drive", "https://drive.google.com"),
    ("google docs", "https://docs.google.com"),
    ("youtube", "https://www.youtube.com"),
    ("github", "https://github.com"),
    ("wikipedia", "https://en.wikipedia.org"),
    ("x", "https://x.com"),
    ("twitter", "https://x.com"),
    ("reddit", "https://www.reddit.com"),
    ("linkedin", "https://www.linkedin.com"),
    ("slack", "https://app.slack.com"),
    ("notion", "https://www.notion.so"),
    ("figma", "https://www.figma.com"),
    ("typefully", "https://typefully.com"),
    ("hacker news", "https://news.ycombinator.com"),
    ("maps", "https://www.google.com/maps"),
    ("google maps", "https://www.google.com/maps"),
    ("outlook", "https://outlook.live.com"),
    ("spotify", "https://open.spotify.com"),
    ("netflix", "https://www.netflix.com"),
    ("amazon", "https://www.amazon.com"),
];

/// The file the operator edits, under Ghost's own folder.
pub fn file() -> Option<PathBuf> {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(config.join("ghost").join("desktop-sites.json"))
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sites(BTreeMap<String, String>);

impl Sites {
    pub fn built_in() -> Self {
        Self(
            BUILT_IN
                .iter()
                .map(|(n, u)| ((*n).to_owned(), (*u).to_owned()))
                .collect(),
        )
    }

    /// The built-in list and the operator's file. A file that does not
    /// read, or an entry that is not an https address, is ignored.
    pub fn load() -> Self {
        let mut sites = Self::built_in();
        if let Some(path) = file() {
            sites.merge_file(&path);
        }
        sites
    }

    pub fn merge_file(&mut self, path: &Path) {
        let Ok(meta) = std::fs::metadata(path) else {
            return;
        };
        if !meta.is_file() || meta.len() > 64 * 1024 {
            return;
        }
        let Ok(text) = std::fs::read_to_string(path) else {
            return;
        };
        self.merge_json(&text);
    }

    pub fn merge_json(&mut self, text: &str) {
        let Ok(map) = serde_json::from_str::<BTreeMap<String, String>>(text) else {
            return;
        };
        for (name, url) in map.into_iter().take(512) {
            let name = super::rank::normal(&name);
            if !name.is_empty() && name.len() <= 64 && valid_url(&url) {
                self.0.insert(name, url);
            }
        }
    }

    pub fn get(&self, name: &str) -> Option<Site> {
        self.0.get(name).map(|url| Site {
            name: name.to_owned(),
            url: url.clone(),
        })
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0.iter().map(|(n, u)| (n.as_str(), u.as_str()))
    }
}

fn valid_url(url: &str) -> bool {
    url.len() <= 2048
        && url.starts_with("https://")
        && url.len() > "https://".len()
        && !url.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// "grok.com", "www.example.org": a bare domain the person spelled out.
pub fn domain(phrase: &str) -> Option<Site> {
    let spaced = format!(" {} ", phrase.trim()).replace(" dot ", ".");
    let compact: String = spaced.split_whitespace().collect::<Vec<_>>().join("");
    let (host, tld) = compact.rsplit_once('.')?;
    let ok = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
    };
    (ok(host) && (2..=12).contains(&tld.len()) && tld.chars().all(|c| c.is_ascii_alphabetic()))
        .then(|| Site {
            name: compact.clone(),
            url: format!("https://{compact}"),
        })
}
