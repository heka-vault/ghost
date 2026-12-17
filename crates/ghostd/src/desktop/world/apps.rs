//! Installed applications as the model holds them, the kinds of
//! application a noun names, the folders a request may name, and the words
//! that ask for the application list itself.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::super::shell::{AppEntry, Catalog};

/// One installed, visible application (a freedesktop desktop entry).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct App {
    pub desktop_id: String,
    pub name: String,
    pub generic_name: Option<String>,
    pub keywords: Vec<String>,
    pub categories: Vec<String>,
    /// The program's file name (`gnome-calculator`), never its arguments.
    pub exec: String,
    pub startup_wm_class: Option<String>,
    /// Runs inside a terminal.
    pub terminal: bool,
}

/// The catalog as of one scan of the application directories.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Apps {
    /// Increases with every rescan that found a change.
    pub version: u64,
    /// Sorted by visible name.
    pub entries: Vec<App>,
    /// The session's default web browser and file manager (mimeapps.list),
    /// by desktop id, when one is set and installed.
    pub browser: Option<String>,
    pub files: Option<String>,
    /// Folders the person's own words may name, from user-dirs.dirs.
    pub folders: Vec<Folder>,
    /// Websites by name (`sites.rs`): built in and the operator's file.
    #[serde(default)]
    pub sites: Vec<super::Site>,
    /// The person's applications by role ("my browser", "my editor", "my
    /// terminal", "my files", "my IDE"): role name to desktop id, from the
    /// session's default applications and the operator's file
    /// (`roles_file`), which wins.
    #[serde(default)]
    pub roles: std::collections::BTreeMap<String, String>,
    /// The web search address, with `{query}` where the words go.
    #[serde(default)]
    pub search: String,
}

/// The default web search when the operator's file names none.
pub const SEARCH: &str = "https://www.google.com/search?q={query}";

/// Roles a person names, and the words that name each.
pub const ROLES: &[(&str, &[&str])] = &[
    ("browser", &["browser", "web browser", "internet"]),
    ("editor", &["editor", "text editor", "notepad"]),
    (
        "terminal",
        &["terminal", "console", "shell", "command line"],
    ),
    (
        "files",
        &[
            "files",
            "file manager",
            "file browser",
            "explorer",
            "finder",
        ],
    ),
    (
        "ide",
        &[
            "ide",
            "code editor",
            "development environment",
            "coding app",
        ],
    ),
    ("calculator", &["calculator", "calc"]),
    ("mail", &["mail", "email", "e mail", "mail app"]),
];

/// The role the words name ("my browser", "the terminal"), if any.
pub fn role_for(words: &str) -> Option<&'static str> {
    ROLES
        .iter()
        .find(|(_, names)| names.contains(&words))
        .map(|(role, _)| *role)
}

/// The operator's own roles and search address, under Ghost's folder:
/// `{"ide": "t3code.desktop", "terminal": "foot.desktop",
///   "search": "https://duckduckgo.com/?q={query}"}`.
pub fn roles_file() -> Option<PathBuf> {
    super::sites::file().map(|f| f.with_file_name("desktop-roles.json"))
}

/// A folder by the name a person says ("downloads") and its absolute path.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Folder {
    pub name: String,
    pub path: String,
}

impl App {
    pub fn from_entry(entry: &AppEntry) -> Self {
        let exec = entry
            .argv
            .first()
            .and_then(|p| Path::new(p).file_name())
            .map(|f| f.to_string_lossy().into_owned())
            .unwrap_or_default();
        Self {
            desktop_id: entry.desktop_id.clone(),
            name: entry.name.clone(),
            generic_name: entry.generic_name.clone(),
            keywords: entry.keywords.clone(),
            categories: entry.categories.clone(),
            exec,
            startup_wm_class: entry.startup_wm_class.clone(),
            terminal: entry.terminal,
        }
    }

    /// A window's Wayland app id or X11 class belongs to this entry: the
    /// desktop id's stem, its last dotted part, the window class it
    /// declares or the program's name, compared without case.
    pub fn owns(&self, app_id: &str) -> bool {
        let app_id = app_id.trim().trim_end_matches(".desktop");
        if app_id.is_empty() {
            return false;
        }
        let stem = self.desktop_id.trim_end_matches(".desktop");
        let last = stem.rsplit('.').next().unwrap_or(stem);
        let same = |v: &str| !v.is_empty() && v.eq_ignore_ascii_case(app_id);
        same(stem)
            || same(&self.exec)
            || self.startup_wm_class.as_deref().is_some_and(same)
            || (last.len() > 3 && same(last) && stem.contains('.'))
    }

    pub fn is(&self, category: &str) -> bool {
        self.categories
            .iter()
            .any(|c| c.eq_ignore_ascii_case(category))
    }
}

impl Apps {
    /// Scan the session's application directories (XDG, Flatpak, Snap).
    pub fn load(version: u64) -> Self {
        let catalog = Catalog::load_default();
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| home.as_ref().map(|h| h.join(".config")));
        let mimeapps = config
            .as_ref()
            .and_then(|c| std::fs::read_to_string(c.join("mimeapps.list")).ok())
            .unwrap_or_default();
        let dirs = config
            .as_ref()
            .and_then(|c| std::fs::read_to_string(c.join("user-dirs.dirs")).ok())
            .unwrap_or_default();
        let mut apps = Self::from_catalog(version, &catalog, &mimeapps, home.as_deref(), &dirs);
        if let Some(text) = roles_file()
            .filter(|f| std::fs::metadata(f).is_ok_and(|m| m.is_file() && m.len() <= 64 * 1024))
            .and_then(|f| std::fs::read_to_string(f).ok())
        {
            apps.merge_roles(&text);
        }
        apps.sites = super::Sites::load()
            .iter()
            .map(|(name, url)| super::Site {
                name: name.to_owned(),
                url: url.to_owned(),
            })
            .collect();
        apps
    }

    pub fn from_catalog(
        version: u64,
        catalog: &Catalog,
        mimeapps: &str,
        home: Option<&Path>,
        user_dirs: &str,
    ) -> Self {
        let entries: Vec<App> = catalog.entries().iter().map(App::from_entry).collect();
        let installed = |id: &str| entries.iter().any(|a| a.desktop_id == id);
        let default_for = |mime: &str| default_handler(mimeapps, mime).filter(|id| installed(id));
        let browser = default_for("x-scheme-handler/https")
            .or_else(|| default_for("text/html"))
            .or_else(|| first_of(&entries, "WebBrowser"));
        let files = default_for("inode/directory").or_else(|| first_of(&entries, "FileManager"));
        Self {
            version,
            entries,
            browser,
            files,
            folders: home.map(|h| folders(h, user_dirs)).unwrap_or_default(),
            sites: super::Sites::built_in()
                .iter()
                .map(|(name, url)| super::Site {
                    name: name.to_owned(),
                    url: url.to_owned(),
                })
                .collect(),
            roles: Default::default(),
            search: SEARCH.to_owned(),
        }
        .with_default_roles(mimeapps)
    }

    /// Roles from the session's default applications, then the usual
    /// member of each kind.
    fn with_default_roles(mut self, mimeapps: &str) -> Self {
        let installed = |id: &str| self.entries.iter().any(|a| a.desktop_id == id);
        let mut roles = std::collections::BTreeMap::new();
        for (role, mime, kind) in [
            ("browser", "x-scheme-handler/https", "WebBrowser"),
            ("files", "inode/directory", "FileManager"),
            ("editor", "text/plain", "TextEditor"),
            ("mail", "x-scheme-handler/mailto", "Email"),
            ("terminal", "", "TerminalEmulator"),
            ("calculator", "", "Calculator"),
            ("ide", "", "IDE"),
        ] {
            let chosen = (!mime.is_empty())
                .then(|| default_handler(mimeapps, mime))
                .flatten()
                .filter(|id| installed(id))
                .or_else(|| self.default_of(kind).map(|a| a.desktop_id.clone()));
            if let Some(id) = chosen {
                roles.insert(role.to_owned(), id);
            }
        }
        self.roles = roles;
        self
    }

    /// The operator's file: a role to an installed desktop id, and
    /// `search` to an https address with `{query}`. Anything else is
    /// ignored.
    pub fn merge_roles(&mut self, text: &str) {
        let Ok(map) = serde_json::from_str::<std::collections::BTreeMap<String, String>>(text)
        else {
            return;
        };
        for (role, value) in map.into_iter().take(64) {
            let role = role.trim().to_lowercase();
            if role == "search" {
                if value.starts_with("https://")
                    && value.contains("{query}")
                    && value.len() <= 1024
                    && !value.chars().any(|c| c.is_whitespace() || c.is_control())
                {
                    self.search = value;
                }
            } else if ROLES.iter().any(|(r, _)| *r == role) && self.get(&value).is_some() {
                self.roles.insert(role, value);
            }
        }
    }

    /// The application in a role, when installed.
    pub fn in_role(&self, role: &str) -> Option<&App> {
        self.roles.get(role).and_then(|id| self.get(id))
    }

    /// The search address for these words.
    pub fn search_url(&self, query: &str) -> String {
        let template = if self.search.is_empty() {
            SEARCH
        } else {
            &self.search
        };
        let mut encoded = String::new();
        for b in query.trim().bytes() {
            match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                    encoded.push(b as char)
                }
                b' ' => encoded.push('+'),
                _ => encoded.push_str(&format!("%{b:02X}")),
            }
        }
        template.replace("{query}", &encoded)
    }

    pub fn get(&self, desktop_id: &str) -> Option<&App> {
        self.entries.iter().find(|a| a.desktop_id == desktop_id)
    }

    /// The installed application a window belongs to.
    pub fn owner_of(&self, app_id: &str) -> Option<&App> {
        self.entries.iter().find(|a| a.owns(app_id))
    }

    /// The default (or first) installed application of a kind.
    pub fn default_of(&self, category: &str) -> Option<&App> {
        let preferred = match category {
            "WebBrowser" => self.browser.as_deref(),
            "FileManager" => self.files.as_deref(),
            _ => None,
        };
        preferred
            .and_then(|id| self.get(id))
            .or_else(|| {
                // A preference among the usual members of a kind, then the
                // first in name order.
                let usual: &[&str] = match category {
                    "TerminalEmulator" => &[
                        "foot",
                        "ptyxis",
                        "gnome-terminal",
                        "kgx",
                        "kitty",
                        "alacritty",
                        "konsole",
                        "wezterm",
                        "xterm",
                    ],
                    "Calculator" => &["gnome-calculator", "kcalc", "qalculate-gtk", "galculator"],
                    "TextEditor" => &["gnome-text-editor", "gedit", "kate", "mousepad"],
                    _ => &[],
                };
                usual.iter().find_map(|exec| {
                    self.entries
                        .iter()
                        .find(|a| a.exec == *exec && a.is(category))
                })
            })
            .or_else(|| self.entries.iter().find(|a| a.is(category)))
    }
}

fn first_of(entries: &[App], category: &str) -> Option<String> {
    entries
        .iter()
        .find(|a| a.is(category))
        .map(|a| a.desktop_id.clone())
}

/// The first desktop id `[Default Applications]` gives a mime type.
fn default_handler(mimeapps: &str, mime: &str) -> Option<String> {
    let mut in_defaults = false;
    for line in mimeapps.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_defaults = line == "[Default Applications]";
            continue;
        }
        if !in_defaults {
            continue;
        }
        if let Some((key, value)) = line.split_once('=')
            && key.trim() == mime
        {
            return value
                .split(';')
                .map(str::trim)
                .find(|v| !v.is_empty())
                .map(str::to_owned);
        }
    }
    None
}

/// The person's own folders: home, and every `XDG_*_DIR` that is set,
/// named by its key ("downloads", "documents"), existing ones only.
fn folders(home: &Path, user_dirs: &str) -> Vec<Folder> {
    let mut out = vec![Folder {
        name: "home".into(),
        path: home.to_string_lossy().into_owned(),
    }];
    let defaults = [
        ("DESKTOP", "Desktop"),
        ("DOWNLOAD", "Downloads"),
        ("DOCUMENTS", "Documents"),
        ("MUSIC", "Music"),
        ("PICTURES", "Pictures"),
        ("VIDEOS", "Videos"),
    ];
    for (key, default) in defaults {
        let set = user_dirs.lines().find_map(|line| {
            let value = line
                .trim()
                .strip_prefix(&format!("XDG_{key}_DIR="))?
                .trim_matches('"');
            Some(match value.strip_prefix("$HOME") {
                Some(rest) => home.join(rest.trim_start_matches('/')),
                None => PathBuf::from(value),
            })
        });
        let path = set.unwrap_or_else(|| home.join(default));
        if path.is_absolute() && path != home && path.is_dir() {
            let name = match key {
                "DOWNLOAD" => "downloads".to_owned(),
                other => other.to_lowercase(),
            };
            out.push(Folder {
                name,
                path: path.to_string_lossy().into_owned(),
            });
        }
    }
    out
}

/// Kinds of application a noun names, as freedesktop categories. The
/// first category is the kind; the request still ranks every entry.
pub fn categories_for(word: &str) -> &'static [&'static str] {
    match word {
        "terminal" | "terminals" | "console" | "shell" | "command line" | "commandline"
        | "command prompt" => &["TerminalEmulator"],
        "browser" | "web browser" | "web" | "internet" => &["WebBrowser"],
        "calculator" | "calc" => &["Calculator"],
        "files" | "file manager" | "file browser" | "explorer" | "file explorer" | "folders"
        | "finder" => &["FileManager"],
        "editor" | "text editor" | "notepad" | "notes" => &["TextEditor"],
        "settings" | "control panel" | "preferences" | "system settings" => &["Settings"],
        "mail" | "email" | "e mail" => &["Email"],
        "calendar" => &["Calendar"],
        "music" | "music player" => &["Music", "Audio"],
        "video" | "video player" | "movies" => &["Video", "Player"],
        "image viewer" | "photos" | "pictures" | "images" => &["Viewer", "Photography"],
        "chat" => &["Chat", "InstantMessaging"],
        "code editor" | "ide" => &["Development", "IDE"],
        _ => &[],
    }
}

/// The words ask for the application list itself, not an application.
/// "Finder" alone is the file manager (as on a Mac); it is also offered
/// as the list, for "open the finder so I can see which applications we
/// have" (the decision engine reads the whole sentence).
pub fn launcher_words(phrase: &str) -> bool {
    matches!(
        phrase,
        "finder"
            | "launcher"
            | "app launcher"
            | "application launcher"
            | "applications"
            | "apps"
            | "my apps"
            | "my applications"
            | "all apps"
            | "all applications"
            | "app list"
            | "application list"
            | "list of apps"
            | "list of applications"
            | "start menu"
            | "app drawer"
            | "app menu"
            | "applications menu"
            | "dock"
            | "spotlight"
    )
}

/// A folder named by the words ("downloads", "my downloads folder",
/// "the documents directory", "home folder").
pub fn folder_for<'a>(apps: &'a Apps, phrase: &str) -> Option<&'a Folder> {
    let mut words: Vec<&str> = phrase.split_whitespace().collect();
    let named = words
        .last()
        .is_some_and(|w| matches!(*w, "folder" | "directory" | "dir"));
    if named {
        words.pop();
    }
    let name = words.join(" ");
    let name = match name.as_str() {
        "download" | "downloads" => "downloads",
        "document" | "documents" | "docs" => "documents",
        "picture" | "pictures" | "photos" => "pictures",
        "video" | "videos" => "videos",
        "home" | "my home" | "home directory" => "home",
        "desktop" if named => "desktop",
        "music" if named => "music",
        other => other,
    };
    // "Music", "photos", "videos" and "desktop" alone are applications or
    // the desktop itself; only "… folder" makes them folders.
    let alone = matches!(name, "downloads" | "documents" | "home");
    apps.folders
        .iter()
        .find(|f| f.name == name)
        .filter(|_| named || alone)
}
