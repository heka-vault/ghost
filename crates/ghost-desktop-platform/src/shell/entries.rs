//! Installed application catalog from freedesktop `.desktop` entries
//! (ADR 0082, issue #255).
//!
//! Scans XDG data directories, Flatpak exports and Snap exports in priority
//! order, honours `Hidden`, `NoDisplay`, `OnlyShowIn` and `NotShowIn`, expands
//! `Exec` into a direct `argv` vector (never invoked via a shell and never
//! supplied with on-screen text), and resolves visible names deterministically
//! with numbered choices when names collide.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const MAX_SCAN_DEPTH: usize = 4;
const MAX_ENTRIES: usize = 4096;
const MAX_FILE_BYTES: u64 = 64 * 1024;
const MAX_ARGV_LEN: usize = 128;
const MAX_ARGV_BYTES: usize = 16 * 1024;
const MAX_DESKTOP_ID_BYTES: usize = 255;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum EntrySource {
    User,
    System,
    Flatpak,
    Snap,
    Custom,
}

impl EntrySource {
    pub fn spoken(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::System => "system",
            Self::Flatpak => "Flatpak",
            Self::Snap => "Snap",
            Self::Custom => "local",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchDir {
    pub source: EntrySource,
    pub path: PathBuf,
}

#[derive(Clone, Debug, Default)]
pub struct XdgEnv {
    pub home: Option<PathBuf>,
    pub xdg_data_home: Option<PathBuf>,
    pub xdg_data_dirs: Option<OsString>,
    pub xdg_current_desktop: Option<String>,
    pub path: Option<OsString>,
}

impl XdgEnv {
    pub fn from_process() -> Self {
        Self {
            home: std::env::var_os("HOME").map(PathBuf::from),
            xdg_data_home: std::env::var_os("XDG_DATA_HOME").map(PathBuf::from),
            xdg_data_dirs: std::env::var_os("XDG_DATA_DIRS"),
            xdg_current_desktop: std::env::var("XDG_CURRENT_DESKTOP").ok(),
            path: std::env::var_os("PATH"),
        }
    }

    pub fn current_desktops(&self) -> Vec<String> {
        let desktops: Vec<String> = self
            .xdg_current_desktop
            .as_deref()
            .unwrap_or("ubuntu:GNOME")
            .split(':')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .collect();
        if desktops.is_empty() {
            vec!["ubuntu".into(), "GNOME".into()]
        } else {
            desktops
        }
    }
}

fn classify_dir(path: &Path) -> EntrySource {
    let text = path.to_string_lossy();
    if text.contains("flatpak") {
        EntrySource::Flatpak
    } else if text.contains("snapd") || text.contains("/snap/") {
        EntrySource::Snap
    } else {
        EntrySource::System
    }
}

/// Build the ordered list of `.desktop` application directories to scan:
/// user XDG data home, user Flatpak exports, XDG data dirs, system Flatpak
/// exports, and Snap exports. Duplicates are removed while keeping priority.
pub fn default_search_dirs(env: &XdgEnv) -> Vec<SearchDir> {
    let mut dirs = Vec::new();
    let mut seen = HashSet::new();
    let mut push = |source: EntrySource, path: PathBuf| {
        if seen.insert(path.clone()) {
            dirs.push(SearchDir { source, path });
        }
    };

    let data_home = env
        .xdg_data_home
        .clone()
        .filter(|p| !p.as_os_str().is_empty())
        .or_else(|| env.home.as_ref().map(|h| h.join(".local/share")));

    if let Some(ref home_data) = data_home {
        push(EntrySource::User, home_data.join("applications"));
        push(
            EntrySource::Flatpak,
            home_data.join("flatpak/exports/share/applications"),
        );
    }

    let data_dirs_raw = env
        .xdg_data_dirs
        .clone()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| OsString::from("/usr/local/share:/usr/share"));
    for dir in std::env::split_paths(&data_dirs_raw) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        let app_dir = dir.join("applications");
        let source = classify_dir(&app_dir);
        push(source, app_dir);
    }

    // The system's Flatpak and Snap exports only when the session did not
    // say where its applications are: an explicit XDG_DATA_DIRS is the
    // whole list (a distribution's own sets them in it already; Ghost's
    // disposable sessions set a private catalog).
    let explicit = env.xdg_data_dirs.as_ref().is_some_and(|v| !v.is_empty());
    if !explicit {
        push(
            EntrySource::Flatpak,
            PathBuf::from("/var/lib/flatpak/exports/share/applications"),
        );
        push(
            EntrySource::Snap,
            PathBuf::from("/var/lib/snapd/desktop/applications"),
        );
    }

    dirs
}

#[derive(Clone, Debug)]
pub struct LoadOptions {
    pub current_desktops: Vec<String>,
    pub locale: Option<String>,
    pub check_try_exec: bool,
    pub exec_search_path: Option<OsString>,
}

impl Default for LoadOptions {
    fn default() -> Self {
        Self {
            current_desktops: vec!["ubuntu".into(), "GNOME".into()],
            locale: None,
            check_try_exec: false,
            exec_search_path: None,
        }
    }
}

impl LoadOptions {
    pub fn from_env(env: &XdgEnv) -> Self {
        Self {
            current_desktops: env.current_desktops(),
            locale: None,
            check_try_exec: true,
            exec_search_path: env.path.clone(),
        }
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppEntry {
    pub desktop_id: String,
    pub name: String,
    pub generic_name: Option<String>,
    pub comment: Option<String>,
    pub source: EntrySource,
    /// Direct executable arguments (never passed to a shell).
    pub argv: Vec<String>,
    pub working_dir: Option<PathBuf>,
    pub startup_wm_class: Option<String>,
    pub terminal: bool,
    /// `Keywords`, localized, for finding the entry by what it does.
    #[serde(default)]
    pub keywords: Vec<String>,
    /// `Categories` ("Utility;Calculator;"), for kinds of application.
    #[serde(default)]
    pub categories: Vec<String>,
}

impl fmt::Debug for AppEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AppEntry")
            .field("desktop_id", &self.desktop_id)
            .field("source", &self.source)
            .field("argv_len", &self.argv.len())
            .field("terminal", &self.terminal)
            .finish()
    }
}

impl AppEntry {
    pub fn spoken_name(&self) -> String {
        sanitize_spoken(&self.name, 64)
    }

    /// Describe this choice for a numbered disambiguation list.
    pub fn spoken_choice(&self, disambiguate_source: bool, disambiguate_detail: bool) -> String {
        let mut label = self.spoken_name();
        if disambiguate_source {
            label.push_str(", ");
            label.push_str(self.source.spoken());
        }
        if disambiguate_detail {
            if let Some(comment) = self
                .comment
                .as_deref()
                .map(|c| sanitize_spoken(c, 40))
                .filter(|c| !c.is_empty())
            {
                label.push_str(", ");
                label.push_str(&comment);
            } else {
                let id_short = self
                    .desktop_id
                    .strip_suffix(".desktop")
                    .unwrap_or(&self.desktop_id);
                label.push_str(", ");
                label.push_str(&sanitize_spoken(id_short, 40));
            }
        }
        label
    }

    /// Check whether a Shell window's `app_id` matches this desktop entry.
    pub fn matches_window_app_id(&self, window_app_id: &str) -> bool {
        if window_app_id == self.desktop_id {
            return true;
        }
        let own_stem = self
            .desktop_id
            .strip_suffix(".desktop")
            .unwrap_or(&self.desktop_id);
        let win_stem = window_app_id
            .strip_suffix(".desktop")
            .unwrap_or(window_app_id);
        if win_stem.eq_ignore_ascii_case(own_stem) {
            return true;
        }
        if let Some(wm_class) = &self.startup_wm_class
            && win_stem.eq_ignore_ascii_case(wm_class)
        {
            return true;
        }
        false
    }
}

fn sanitize_spoken(raw: &str, max_chars: usize) -> String {
    raw.chars()
        .filter(|c| !c.is_control())
        .take(max_chars)
        .collect::<String>()
        .trim()
        .to_owned()
}

pub fn normalize_tokens(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

fn strip_leading_article(tokens: &[String]) -> &[String] {
    if tokens.len() > 1 && matches!(tokens[0].as_str(), "the" | "a" | "an") {
        &tokens[1..]
    } else {
        tokens
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resolution {
    Unique(AppEntry),
    Ambiguous(Vec<AppEntry>),
    NotFound,
}

#[derive(Clone, Default)]
pub struct Catalog {
    entries: Vec<AppEntry>,
}

impl fmt::Debug for Catalog {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Catalog")
            .field("entries", &self.entries.len())
            .finish()
    }
}

impl Catalog {
    pub fn from_entries(mut entries: Vec<AppEntry>) -> Self {
        entries.sort_by(|a, b| {
            normalize_tokens(&a.name)
                .cmp(&normalize_tokens(&b.name))
                .then_with(|| a.source.cmp(&b.source))
                .then_with(|| a.desktop_id.cmp(&b.desktop_id))
        });
        Self { entries }
    }

    pub fn load_default() -> Self {
        let env = XdgEnv::from_process();
        let dirs = default_search_dirs(&env);
        let options = LoadOptions::from_env(&env);
        Self::load_from_dirs(&dirs, &options)
    }

    pub fn load_from_dirs(dirs: &[SearchDir], options: &LoadOptions) -> Self {
        let mut seen_ids = HashSet::new();
        let mut entries = Vec::new();

        for search in dirs {
            if entries.len() >= MAX_ENTRIES {
                break;
            }
            if !search.path.is_dir() {
                continue;
            }
            let mut files = Vec::new();
            collect_desktop_files(&search.path, &search.path, 0, &mut files);
            files.sort_by(|a, b| a.0.cmp(&b.0));

            for (desktop_id, full_path) in files {
                if entries.len() >= MAX_ENTRIES {
                    break;
                }
                if !valid_desktop_id(&desktop_id) {
                    continue;
                }
                // First directory in priority order owns this desktop ID even if
                // it hides or suppresses the entry.
                if !seen_ids.insert(desktop_id.clone()) {
                    continue;
                }
                let Ok(meta) = fs::metadata(&full_path) else {
                    continue;
                };
                if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
                    continue;
                }
                let Ok(content) = fs::read_to_string(&full_path) else {
                    continue;
                };
                if let Some(entry) = parse_desktop_entry(
                    &desktop_id,
                    &content,
                    Some(&full_path),
                    search.source,
                    options,
                ) {
                    entries.push(entry);
                }
            }
        }

        Self::from_entries(entries)
    }

    pub fn entries(&self) -> &[AppEntry] {
        &self.entries
    }

    pub fn get(&self, desktop_id: &str) -> Option<&AppEntry> {
        self.entries.iter().find(|e| e.desktop_id == desktop_id)
    }

    /// Resolve a spoken application query deterministically:
    /// 1. Exact normalized match on `Name` (trying full query, then article-stripped).
    /// 2. Whole-word token containment in `Name` (e.g. "chrome" -> "Google Chrome").
    /// 3. Exact normalized match on `GenericName` (e.g. "file manager" -> "Files").
    pub fn resolve(&self, query: &str) -> Resolution {
        let full = normalize_tokens(query);
        if full.is_empty() {
            return Resolution::NotFound;
        }
        let stripped = strip_leading_article(&full);

        // Tier 1: Exact visible Name match.
        let mut exact: Vec<AppEntry> = self
            .entries
            .iter()
            .filter(|e| normalize_tokens(&e.name) == full)
            .cloned()
            .collect();
        if exact.is_empty() && stripped != full.as_slice() {
            exact = self
                .entries
                .iter()
                .filter(|e| normalize_tokens(&e.name) == stripped)
                .cloned()
                .collect();
        }
        if !exact.is_empty() {
            return into_resolution(exact);
        }

        // Tier 2: Whole-word token match inside visible Name.
        let word_matches: Vec<AppEntry> = self
            .entries
            .iter()
            .filter(|e| {
                let name_tokens = normalize_tokens(&e.name);
                stripped
                    .iter()
                    .all(|qt| name_tokens.iter().any(|nt| nt == qt))
            })
            .cloned()
            .collect();
        if !word_matches.is_empty() {
            return into_resolution(word_matches);
        }

        // Tier 3: Exact GenericName match.
        let generic_matches: Vec<AppEntry> = self
            .entries
            .iter()
            .filter(|e| {
                e.generic_name
                    .as_deref()
                    .is_some_and(|g| normalize_tokens(g) == stripped)
            })
            .cloned()
            .collect();
        if !generic_matches.is_empty() {
            return into_resolution(generic_matches);
        }

        Resolution::NotFound
    }
}

fn into_resolution(mut matches: Vec<AppEntry>) -> Resolution {
    match matches.len() {
        0 => Resolution::NotFound,
        1 => Resolution::Unique(matches.remove(0)),
        _ => Resolution::Ambiguous(matches),
    }
}

fn valid_desktop_id(id: &str) -> bool {
    id.len() <= MAX_DESKTOP_ID_BYTES
        && id.ends_with(".desktop")
        && id.len() > ".desktop".len()
        && !id.chars().any(char::is_control)
        && !id.contains('/')
        && !id.contains('\\')
}

fn collect_desktop_files(root: &Path, dir: &Path, depth: usize, out: &mut Vec<(String, PathBuf)>) {
    if depth > MAX_SCAN_DEPTH || out.len() >= MAX_ENTRIES {
        return;
    }
    let Ok(read_dir) = fs::read_dir(dir) else {
        return;
    };
    for item in read_dir.flatten() {
        if out.len() >= MAX_ENTRIES {
            break;
        }
        let path = item.path();
        let Ok(file_type) = item.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            // Only recurse into real directories, never symlinked directories,
            // to prevent traversal cycles.
            collect_desktop_files(root, &path, depth + 1, out);
            continue;
        }
        // Flatpak and Snap exports are regular symlinks pointing to `.desktop` files.
        let is_file = if file_type.is_file() {
            true
        } else if file_type.is_symlink() {
            fs::metadata(&path).is_ok_and(|m| m.is_file())
        } else {
            false
        };
        if !is_file {
            continue;
        }
        if path.extension().and_then(|e| e.to_str()) != Some("desktop") {
            continue;
        }
        let Ok(rel) = path.strip_prefix(root) else {
            continue;
        };
        let Some(rel_str) = rel.to_str() else {
            continue;
        };
        let desktop_id = rel_str.replace('/', "-");
        out.push((desktop_id, path));
    }
}

/// Unescape a freedesktop `.desktop` `string` / `localestring` value.
pub fn unescape_desktop_string(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('s') => out.push(' '),
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Parse a single `.desktop` file's `[Desktop Entry]` group according to the
/// freedesktop Desktop Entry Specification.
pub fn parse_desktop_entry(
    desktop_id: &str,
    content: &str,
    file_path: Option<&Path>,
    source: EntrySource,
    options: &LoadOptions,
) -> Option<AppEntry> {
    if !valid_desktop_id(desktop_id) {
        return None;
    }
    let mut in_desktop_entry = false;
    let mut keys: HashMap<&str, &str> = HashMap::new();

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            if in_desktop_entry {
                break;
            }
            in_desktop_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_desktop_entry {
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            keys.entry(key.trim()).or_insert(value.trim());
        }
    }

    if !in_desktop_entry {
        return None;
    }
    if keys.get("Type").copied() != Some("Application") {
        return None;
    }
    if parse_bool(keys.get("Hidden").copied()) || parse_bool(keys.get("NoDisplay").copied()) {
        return None;
    }

    // Desktop environment visibility filters (`OnlyShowIn` / `NotShowIn`).
    if let Some(only) = keys.get("OnlyShowIn").copied() {
        let allowed: Vec<&str> = only.split(';').filter(|s| !s.is_empty()).collect();
        if !allowed.is_empty()
            && !options
                .current_desktops
                .iter()
                .any(|d| allowed.iter().any(|a| a.eq_ignore_ascii_case(d)))
        {
            return None;
        }
    }
    if let Some(not_in) = keys.get("NotShowIn").copied() {
        let excluded: Vec<&str> = not_in.split(';').filter(|s| !s.is_empty()).collect();
        if options
            .current_desktops
            .iter()
            .any(|d| excluded.iter().any(|e| e.eq_ignore_ascii_case(d)))
        {
            return None;
        }
    }

    if options.check_try_exec
        && let Some(try_exec) = keys.get("TryExec").copied().filter(|v| !v.is_empty())
    {
        let program = unescape_desktop_string(try_exec);
        if !try_exec_available(&program, options.exec_search_path.as_deref()) {
            return None;
        }
    }

    let name = localized_key(&keys, "Name", options.locale.as_deref())
        .map(|v| sanitize_spoken(&unescape_desktop_string(v), 128))
        .filter(|v| !v.is_empty())?;
    let generic_name = localized_key(&keys, "GenericName", options.locale.as_deref())
        .map(|v| sanitize_spoken(&unescape_desktop_string(v), 128))
        .filter(|v| !v.is_empty());
    let comment = localized_key(&keys, "Comment", options.locale.as_deref())
        .map(|v| sanitize_spoken(&unescape_desktop_string(v), 160))
        .filter(|v| !v.is_empty());
    let icon = keys
        .get("Icon")
        .copied()
        .map(unescape_desktop_string)
        .filter(|v| !v.is_empty() && !v.contains('\0'));

    let exec_raw = keys.get("Exec").copied().filter(|v| !v.is_empty())?;
    let argv = expand_exec(exec_raw, &name, icon.as_deref(), file_path)?;

    let working_dir = keys
        .get("Path")
        .copied()
        .map(unescape_desktop_string)
        .filter(|v| !v.is_empty() && !v.contains('\0'))
        .map(PathBuf::from);
    let startup_wm_class = keys
        .get("StartupWMClass")
        .copied()
        .map(unescape_desktop_string)
        .filter(|v| !v.is_empty() && !v.chars().any(char::is_control));
    let terminal = parse_bool(keys.get("Terminal").copied());
    let list = |raw: Option<&str>, most: usize| -> Vec<String> {
        raw.map(unescape_desktop_string)
            .unwrap_or_default()
            .split(';')
            .map(|v| sanitize_spoken(v, 64))
            .filter(|v| !v.is_empty())
            .take(most)
            .collect()
    };
    let keywords = list(
        localized_key(&keys, "Keywords", options.locale.as_deref()),
        32,
    );
    let categories = list(keys.get("Categories").copied(), 16);

    Some(AppEntry {
        desktop_id: desktop_id.to_owned(),
        name,
        generic_name,
        comment,
        source,
        argv,
        working_dir,
        startup_wm_class,
        terminal,
        keywords,
        categories,
    })
}

fn parse_bool(value: Option<&str>) -> bool {
    value.is_some_and(|v| v.eq_ignore_ascii_case("true") || v == "1")
}

fn localized_key<'a>(
    keys: &HashMap<&str, &'a str>,
    base: &str,
    locale: Option<&str>,
) -> Option<&'a str> {
    if let Some(loc) = locale {
        let full = format!("{base}[{loc}]");
        if let Some(v) = keys.get(full.as_str()).copied() {
            return Some(v);
        }
        if let Some((lang, _)) = loc.split_once(['_', '.', '@']) {
            let short = format!("{base}[{lang}]");
            if let Some(v) = keys.get(short.as_str()).copied() {
                return Some(v);
            }
        }
    }
    keys.get(base).copied()
}

fn try_exec_available(program: &str, search_path: Option<&std::ffi::OsStr>) -> bool {
    let path = Path::new(program);
    if path.is_absolute() {
        return is_executable_file(path);
    }
    let Some(paths) = search_path else {
        return false;
    };
    std::env::split_paths(paths).any(|dir| is_executable_file(&dir.join(path)))
}

#[cfg(unix)]
fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).is_ok_and(|m| m.is_file() && (m.permissions().mode() & 0o111) != 0)
}

#[cfg(not(unix))]
fn is_executable_file(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_file())
}

/// Tokenize and expand a `.desktop` `Exec` value into an `argv` vector with no
/// file/URL arguments. Never passes commands through a shell.
///
/// Field code behaviour (Desktop Entry Spec v1.5, no files/URIs supplied):
/// - `%f`, `%F`, `%u`, `%U`: argument omitted (matching GLib `g_desktop_app_info_launch`).
/// - `%i`: expanded to `["--icon", icon]` when `icon` is present, omitted otherwise.
/// - `%c`: replaced with the entry's translated `Name` (never on-screen text).
/// - `%k`: replaced with the `.desktop` file path (if known).
/// - `%%`: literal `%`.
/// - Deprecated codes (`%d`, `%D`, `%n`, `%N`, `%v`, `%m`): dropped.
pub fn expand_exec(
    raw_exec: &str,
    app_name: &str,
    icon: Option<&str>,
    desktop_file_path: Option<&Path>,
) -> Option<Vec<String>> {
    // Layer 1: Desktop Entry string unescaping.
    let unescaped = unescape_desktop_string(raw_exec);
    if unescaped.contains('\0') {
        return None;
    }
    // Layer 2: Desktop Entry Exec argument splitting & double-quote unescaping.
    let raw_tokens = split_exec_tokens(&unescaped)?;
    if raw_tokens.is_empty() {
        return None;
    }

    // Layer 3: Field code expansion with empty file/URI list.
    let mut argv = Vec::with_capacity(raw_tokens.len());
    let mut total_bytes = 0usize;

    for token in raw_tokens {
        if token == "%i" {
            if let Some(icon_name) = icon.filter(|s| !s.is_empty()) {
                push_arg(&mut argv, &mut total_bytes, "--icon".into())?;
                push_arg(&mut argv, &mut total_bytes, icon_name.to_owned())?;
            }
            continue;
        }
        if let Some(expanded) = expand_token_field_codes(&token, app_name, desktop_file_path) {
            push_arg(&mut argv, &mut total_bytes, expanded)?;
        }
    }

    if argv.is_empty() || argv[0].is_empty() {
        return None;
    }
    Some(argv)
}

fn push_arg(argv: &mut Vec<String>, total_bytes: &mut usize, arg: String) -> Option<()> {
    if arg.contains('\0') || argv.len() >= MAX_ARGV_LEN {
        return None;
    }
    *total_bytes = total_bytes.checked_add(arg.len())?;
    if *total_bytes > MAX_ARGV_BYTES {
        return None;
    }
    argv.push(arg);
    Some(())
}

fn split_exec_tokens(exec: &str) -> Option<Vec<String>> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_token = false;
    let mut in_quotes = false;
    let mut chars = exec.chars();

    while let Some(c) = chars.next() {
        if in_quotes {
            match c {
                '"' => {
                    in_quotes = false;
                }
                '\\' => {
                    let next = chars.next()?;
                    match next {
                        '"' | '`' | '$' | '\\' => current.push(next),
                        other => {
                            current.push('\\');
                            current.push(other);
                        }
                    }
                }
                other => current.push(other),
            }
        } else {
            match c {
                ' ' | '\t' | '\n' | '\r' => {
                    if in_token {
                        tokens.push(std::mem::take(&mut current));
                        in_token = false;
                    }
                }
                '"' => {
                    in_quotes = true;
                    in_token = true;
                }
                '\\' => {
                    in_token = true;
                    let next = chars.next()?;
                    current.push(next);
                }
                other => {
                    in_token = true;
                    current.push(other);
                }
            }
        }
    }
    if in_quotes {
        return None;
    }
    if in_token {
        tokens.push(current);
    }
    Some(tokens)
}

/// Expand field codes in a single token. Returns `None` if the token must be
/// dropped (e.g., it contains `%f`/`%F`/`%u`/`%U` with no files/URIs provided,
/// or consists solely of deprecated/empty field codes).
fn expand_token_field_codes(
    token: &str,
    app_name: &str,
    desktop_file_path: Option<&Path>,
) -> Option<String> {
    if !token.contains('%') {
        return Some(token.to_owned());
    }
    let mut out = String::with_capacity(token.len());
    let mut chars = token.chars();
    let mut had_dropped_only_code = false;

    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        let Some(code) = chars.next() else {
            break;
        };
        match code {
            '%' => out.push('%'),
            // File / URL field codes: with no file or URL argument supplied,
            // omit the entire argument (matches GLib g_desktop_app_info_launch).
            'f' | 'F' | 'u' | 'U' => return None,
            'c' => out.push_str(app_name),
            'k' => {
                if let Some(p) = desktop_file_path.and_then(|p| p.to_str()) {
                    out.push_str(p);
                } else {
                    had_dropped_only_code = true;
                }
            }
            // Deprecated or unsupported single-token codes.
            'd' | 'D' | 'n' | 'N' | 'v' | 'm' | 'i' => {
                had_dropped_only_code = true;
            }
            _ => {
                had_dropped_only_code = true;
            }
        }
    }
    if out.is_empty() && had_dropped_only_code {
        None
    } else {
        Some(out)
    }
}
