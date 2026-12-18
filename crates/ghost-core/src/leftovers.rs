//! What Ghost leaves on this computer, and taking it off again (ADR 0071).
//!
//! One typed inventory of every file, folder, unit, and keyring item Ghost writes under the
//! operator's home/runtime folders, grouped into categories. Every path removed is checked
//! to be under the home or runtime directory, never either root itself, and never followed
//! through a symlink out of those directories.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use serde::Serialize;

/// The app's identifier (`tauri.conf.json`): the webview's and the shell's own folders.
pub const APP_ID: &str = "dev.heka.ghost";
/// The app's binary and package name.
pub const APP_NAME: &str = "heka-ghost-desktop";
/// The package to remove when Ghost came from the .deb.
pub const PACKAGE: &str = "heka-ghost-desktop";
/// The headless daemon's user unit (from a checkout).
pub const DAEMON_UNIT: &str = "ghostd.service";
/// The hidden desktop entry under which Escape cancels a dictation.
pub const ESCAPE_ENTRY: &str = "heka-ghost-desktop.Cancel.desktop";
/// The optional GNOME Shell helper (`apps/desktop/gnome-shell/`).
pub const GNOME_EXTENSION: &str = "ghost-desktop@heka.dev";
/// The link kept under `$XDG_STATE_HOME/ghost/installed`.
pub const INSTALLED_LINK: &str = "installed";

/// The categories asked during uninstall, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Category {
    Running,
    OtherTools,
    SpeechModels,
    AppStorage,
    Data,
    Vault,
}

impl Category {
    pub const ALL: [Category; 6] = [
        Category::Running,
        Category::OtherTools,
        Category::SpeechModels,
        Category::AppStorage,
        Category::Data,
        Category::Vault,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Category::Running => "running",
            Category::OtherTools => "other-tools",
            Category::SpeechModels => "speech-models",
            Category::AppStorage => "app-storage",
            Category::Data => "data",
            Category::Vault => "vault",
        }
    }

    pub fn parse(id: &str) -> Option<Category> {
        Category::ALL.into_iter().find(|c| c.id() == id.trim())
    }

    pub fn title(self) -> &'static str {
        match self {
            Category::Running => "What keeps running or starts by itself",
            Category::OtherTools => "Desktop shortcuts and CLI commands",
            Category::SpeechModels => "The speech models Ghost downloaded",
            Category::AppStorage => "The app's own storage",
            Category::Data => "Your data",
            Category::Vault => "Your passwords",
        }
    }

    /// Plain sentence shown under the title.
    pub fn sentence(self) -> &'static str {
        match self {
            Category::Running => {
                "Ghost's entry in Start at login, the GNOME Shell helper if installed, and \
                 the user service if installed from a checkout."
            }
            Category::OtherTools => {
                "The ghostd command Ghost put in ~/.local/bin for the AppImage, and the \
                 hidden desktop entry that lets Escape cancel dictation."
            }
            Category::SpeechModels => {
                "Parakeet and Silero VAD, which Ghost downloaded for local dictation. Ghost \
                 can download them again."
            }
            Category::AppStorage => {
                "The window's own storage and cache, the app's log and choices, and the files \
                 Ghost keeps while it runs."
            }
            Category::Data => {
                "Ghost's configuration folder (settings.env), dictation settings and custom \
                 dictionary, debug audio log, and local error reports."
            }
            Category::Vault => "The password vault and its key in your login keyring.",
        }
    }

    /// Warning shown before removal for irreversible data.
    pub fn warning(self) -> Option<&'static str> {
        match self {
            Category::Data => Some(
                "Your dictation settings, dictionary, and configuration are deleted and cannot \
                 be recovered.",
            ),
            Category::Vault => {
                Some("Every password saved in Ghost is deleted and cannot be recovered.")
            }
            _ => None,
        }
    }

    /// Whether the operator's own settings/keys are in it: asked last, No by default, and
    /// preserved by `--keep-data`.
    pub fn is_the_persons(self) -> bool {
        matches!(self, Category::Data | Category::Vault)
    }
}

/// How an item is removed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case", tag = "kind", content = "name")]
pub enum Removal {
    /// Its paths are deleted.
    Paths,
    /// A user unit: stopped and disabled, then its paths deleted and systemd reloaded.
    UserUnit(String),
    /// GNOME's own `gnome-extensions uninstall`, or the folder when that is not there.
    GnomeExtension,
    /// The vault's key in the login keyring.
    KeyringItem,
}

/// One thing Ghost left on disk or in the keyring.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Item {
    pub category: Category,
    /// Stable identifier within the inventory (`autostart`, `speech-models`, `vault`, ...).
    pub key: String,
    /// What it is, in plain words.
    pub what: String,
    /// The files and folders it deletes (empty for a keyring item).
    pub paths: Vec<PathBuf>,
    /// Paths inside `paths` that stay (e.g., the vault inside the data folder).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub keep: Vec<PathBuf>,
    pub removal: Removal,
    /// Bytes on disk now (excluding `keep`).
    pub size: u64,
    /// Whether any of it exists now.
    pub exists: bool,
    /// Optional note for the operator.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Where Ghost's folders live on this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Places {
    pub home: PathBuf,
    pub config_home: PathBuf,
    pub data_home: PathBuf,
    pub cache_home: PathBuf,
    pub state_home: PathBuf,
    /// `$XDG_RUNTIME_DIR`, when set.
    pub runtime: Option<PathBuf>,
    /// `~/.config/ghost` (`GHOST_CONFIG_DIR`).
    pub ghost_config: PathBuf,
    /// `~/.local/share/ghost` (`GHOST_DATA_DIR`).
    pub ghost_data: PathBuf,
    /// `~/.cache/ghost` (`GHOST_CACHE_DIR`).
    pub ghost_cache: PathBuf,
    /// Extra files outside standard folders.
    pub elsewhere: Vec<PathBuf>,
}

fn non_empty(v: Option<&String>) -> Option<PathBuf> {
    v.filter(|s| !s.trim().is_empty()).map(PathBuf::from)
}

impl Places {
    /// Standard XDG and Ghost directories for `home` under `env`.
    pub fn standard(home: &Path, env: &BTreeMap<String, String>) -> Self {
        let xdg =
            |name: &str, rel: &str| non_empty(env.get(name)).unwrap_or_else(|| home.join(rel));
        let config_home = xdg("XDG_CONFIG_HOME", ".config");
        let data_home = xdg("XDG_DATA_HOME", ".local/share");
        let cache_home = xdg("XDG_CACHE_HOME", ".cache");
        let state_home = xdg("XDG_STATE_HOME", ".local/state");
        Self {
            ghost_config: non_empty(env.get("GHOST_CONFIG_DIR"))
                .unwrap_or_else(|| home.join(".config/ghost")),
            ghost_data: non_empty(env.get("GHOST_DATA_DIR"))
                .unwrap_or_else(|| home.join(".local/share/ghost")),
            ghost_cache: non_empty(env.get("GHOST_CACHE_DIR"))
                .unwrap_or_else(|| home.join(".cache/ghost")),
            runtime: non_empty(env.get("XDG_RUNTIME_DIR")),
            home: home.to_path_buf(),
            config_home,
            data_home,
            cache_home,
            state_home,
            elsewhere: Vec::new(),
        }
    }

    /// `$XDG_STATE_HOME/ghost`: the shell's log, its choices, and the installed link.
    pub fn ghost_state(&self) -> PathBuf {
        self.state_home.join("ghost")
    }

    /// The installed link under `$XDG_STATE_HOME/ghost/installed`.
    pub fn installed_link(&self) -> PathBuf {
        self.ghost_state().join(INSTALLED_LINK)
    }

    fn user_units(&self) -> PathBuf {
        self.config_home.join("systemd/user")
    }

    /// The vault and its lock file.
    pub fn vault_paths(&self) -> Vec<PathBuf> {
        let vault = self.ghost_data.join(crate::passwords::VAULT_FILE);
        let lock = vault.with_file_name(format!("{}.lock", crate::passwords::VAULT_FILE));
        vec![vault, lock]
    }
}

/// What the inventory asks of the computer beyond its files.
pub trait Look {
    /// Whether the vault's key is in the login keyring: `None` when the keyring cannot say.
    fn keyring_has_key(&self) -> Option<bool>;
}

/// Nothing beyond the files: the keyring is not queried.
pub struct FilesOnly;

impl Look for FilesOnly {
    fn keyring_has_key(&self) -> Option<bool> {
        None
    }
}

/// Bytes on disk under `path`, never following a symlink.
pub fn size_of(path: &Path) -> u64 {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return 0;
    };
    if !meta.is_dir() {
        return meta.len();
    }
    std::fs::read_dir(path)
        .map(|rd| rd.flatten().map(|e| size_of(&e.path())).sum())
        .unwrap_or(0)
}

fn there(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

fn item(category: Category, key: &str, what: &str, paths: Vec<PathBuf>, removal: Removal) -> Item {
    Item {
        category,
        key: key.into(),
        what: what.into(),
        paths,
        keep: Vec::new(),
        removal,
        size: 0,
        exists: false,
        note: None,
    }
}

/// Every item for these places, with sizes and presence filled in.
pub fn inventory(p: &Places, look: &dyn Look) -> Vec<Item> {
    let mut items = Vec::new();
    let units = p.user_units();

    // (a) What keeps running or starts by itself.
    items.push(item(
        Category::Running,
        "autostart",
        "Ghost in Start at login",
        vec![
            p.home
                .join(".config/autostart")
                .join(format!("{APP_NAME}.desktop")),
        ],
        Removal::Paths,
    ));
    items.push(item(
        Category::Running,
        "gnome-shell-helper",
        "The GNOME Shell helper for the floating bubble",
        vec![
            p.data_home
                .join("gnome-shell/extensions")
                .join(GNOME_EXTENSION),
        ],
        Removal::GnomeExtension,
    ));
    items.push(item(
        Category::Running,
        "headless-service",
        "Ghost's user service, installed from a checkout",
        vec![
            units.join(DAEMON_UNIT),
            units.join("default.target.wants").join(DAEMON_UNIT),
            units.join(format!("{DAEMON_UNIT}.d")),
        ],
        Removal::UserUnit(DAEMON_UNIT.into()),
    ));

    // (b) Desktop shortcuts and CLI commands.
    let command = crate::ghostd_command::path(&p.home);
    items.push(item(
        Category::OtherTools,
        "ghostd-command",
        "The ghostd command Ghost put in ~/.local/bin for the AppImage",
        if crate::ghostd_command::is_ours(&command) {
            vec![command]
        } else {
            Vec::new()
        },
        Removal::Paths,
    ));
    items.push(item(
        Category::OtherTools,
        "escape-entry",
        "The hidden desktop entry that lets Escape cancel dictation",
        vec![p.data_home.join("applications").join(ESCAPE_ENTRY)],
        Removal::Paths,
    ));

    // (c) Speech models.
    items.push(item(
        Category::SpeechModels,
        "speech-models",
        "Parakeet, Silero VAD, and Ghost's model cache",
        vec![p.ghost_cache.clone()],
        Removal::Paths,
    ));

    // (d) App storage.
    let mut storage = vec![
        p.data_home.join(APP_ID),
        p.cache_home.join(APP_ID),
        p.config_home.join(APP_ID),
        p.data_home.join(APP_NAME),
        p.cache_home.join(APP_NAME),
        p.ghost_state(),
    ];
    if let Some(rt) = &p.runtime {
        storage.push(rt.join("ghost"));
    }
    items.push(item(
        Category::AppStorage,
        "app-storage",
        "The window's storage and cache, the app's log and choices, Ghost's runtime files",
        storage,
        Removal::Paths,
    ));

    // (e) The operator's data.
    let d = &p.ghost_data;
    items.push(item(
        Category::Data,
        "ghost-folder",
        "Ghost's configuration folder (settings.env)",
        vec![p.ghost_config.clone()],
        Removal::Paths,
    ));
    items.push(item(
        Category::Data,
        "debug-log",
        "Debug audio log, kept only while debug mode is on",
        vec![d.join("debug-audio.log")],
        Removal::Paths,
    ));
    items.push(item(
        Category::Data,
        "error-reports",
        "Local error reports and this install's random id",
        vec![d.join("reports")],
        Removal::Paths,
    ));
    let mut rest = item(
        Category::Data,
        "data-folder",
        "Dictation settings, custom dictionary, and other files in Ghost's data folder",
        vec![d.clone()],
        Removal::Paths,
    );
    rest.keep = p.vault_paths();
    items.push(rest);
    for (n, path) in p.elsewhere.iter().enumerate() {
        items.push(item(
            Category::Data,
            &format!("elsewhere-{n}"),
            "A file Ghost's settings keep outside its folders",
            vec![path.clone()],
            Removal::Paths,
        ));
    }

    // (f) The password vault.
    let mut vault = item(
        Category::Vault,
        "vault",
        "The password vault",
        p.vault_paths(),
        Removal::Paths,
    );
    vault.note = Some("Every password saved in Ghost is deleted and cannot be recovered.".into());
    items.push(vault);
    let mut key = item(
        Category::Vault,
        "keyring-key",
        "The vault's key in your login keyring (\"Ghost passwords vault key\")",
        Vec::new(),
        Removal::KeyringItem,
    );
    key.exists = look.keyring_has_key().unwrap_or(false);
    if look.keyring_has_key().is_none() {
        key.note = Some("Ghost could not ask your keyring; it will try when removing.".into());
    }
    items.push(key);

    // Sizes and presence: an item's size excludes anything another item deletes or keeps.
    let all: Vec<(String, Vec<PathBuf>)> = items
        .iter()
        .map(|i| (i.key.clone(), i.paths.clone()))
        .collect();
    for it in &mut items {
        let others: Vec<PathBuf> = all
            .iter()
            .filter(|(k, _)| *k != it.key)
            .flat_map(|(_, ps)| ps.iter().cloned())
            .chain(it.keep.iter().cloned())
            .filter(|q| it.paths.iter().any(|mine| q.starts_with(mine) && q != mine))
            .collect();
        for path in &it.paths {
            let (size, files) = own_size(path, &others);
            it.size += size;
            it.exists |= files > 0 || (there(path) && others.is_empty());
        }
    }
    items
}

fn own_size(path: &Path, others: &[PathBuf]) -> (u64, usize) {
    if others.iter().any(|o| path.starts_with(o)) {
        return (0, 0);
    }
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return (0, 0);
    };
    if !meta.is_dir() {
        return (meta.len(), 1);
    }
    std::fs::read_dir(path)
        .map(|rd| {
            rd.flatten()
                .map(|e| own_size(&e.path(), others))
                .fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1))
        })
        .unwrap_or((0, 0))
}

/// The categories `--keep-data` chooses.
pub fn all_but_data() -> Vec<Category> {
    Category::ALL
        .into_iter()
        .filter(|c| !c.is_the_persons())
        .collect()
}

// --- removing ----------------------------------------------------------------------------

/// Why a path is refused for deletion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// HOME is empty, relative, or `/`.
    NoHome,
    /// Not under the home or runtime directory, or the directory itself.
    Outside(PathBuf),
    /// A parent directory resolves through a symlink outside the allowed roots.
    ThroughALink(PathBuf),
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refused::NoHome => write!(f, "your home folder is not set, so Ghost removes nothing"),
            Refused::Outside(p) => write!(
                f,
                "{} is not inside your home folder, so Ghost leaves it",
                p.display()
            ),
            Refused::ThroughALink(p) => write!(
                f,
                "{} is reached through a link out of your folders, so Ghost leaves it",
                p.display()
            ),
        }
    }
}

/// Whether `home` is usable as a deletion root.
pub fn home_is_usable(home: &Path) -> bool {
    home.is_absolute() && home.components().count() > 1 && !home.as_os_str().is_empty()
}

fn lexically_inside(path: &Path, root: &Path) -> bool {
    path.is_absolute()
        && !path
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
        && path.starts_with(root)
        && path != root
}

/// Check `path` may be removed: strictly under home or runtime, never through an escaping symlink.
pub fn check_path(p: &Places, path: &Path) -> Result<(), Refused> {
    if !home_is_usable(&p.home) {
        return Err(Refused::NoHome);
    }
    let roots: Vec<&Path> = std::iter::once(p.home.as_path())
        .chain(p.runtime.as_deref().filter(|r| home_is_usable(r)))
        .collect();
    let Some(root) = roots.iter().find(|r| lexically_inside(path, r)) else {
        return Err(Refused::Outside(path.to_path_buf()));
    };
    let parent = path.parent().unwrap_or(root);
    let real_roots: Vec<PathBuf> = roots
        .iter()
        .map(|r| std::fs::canonicalize(r).unwrap_or_else(|_| r.to_path_buf()))
        .collect();
    let mut probe = parent.to_path_buf();
    while !there(&probe) {
        match probe.parent() {
            Some(up) => probe = up.to_path_buf(),
            None => break,
        }
    }
    let real = std::fs::canonicalize(&probe).unwrap_or(probe);
    if !real_roots.iter().any(|r| real.starts_with(r)) {
        return Err(Refused::ThroughALink(path.to_path_buf()));
    }
    Ok(())
}

/// Delete one path named by the inventory, leaving `keep` untouched.
pub fn remove_path(p: &Places, path: &Path, keep: &[PathBuf]) -> Result<bool, String> {
    check_path(p, path).map_err(|r| r.to_string())?;
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return Ok(false);
    };
    let keeping: Vec<&PathBuf> = keep.iter().filter(|k| k.starts_with(path)).collect();
    if !meta.is_dir() {
        if keeping.iter().any(|k| *k == path) {
            return Ok(false);
        }
        std::fs::remove_file(path).map_err(|e| format!("{}: {}", path.display(), e.kind()))?;
        return Ok(true);
    }
    if keeping.is_empty() {
        std::fs::remove_dir_all(path).map_err(|e| format!("{}: {}", path.display(), e.kind()))?;
        return Ok(true);
    }
    let mut removed = false;
    let entries =
        std::fs::read_dir(path).map_err(|e| format!("{}: {}", path.display(), e.kind()))?;
    for e in entries.flatten() {
        let child = e.path();
        if keeping.iter().any(|k| **k == child) {
            continue;
        }
        removed |= remove_path(p, &child, keep)?;
    }
    Ok(removed)
}

/// System operations needed beyond file removal.
pub trait Hands {
    fn systemctl(&self, args: &[&str]) -> Result<(), String>;
    fn program(&self, name: &str) -> Option<PathBuf>;
    fn run(&self, argv: &[String]) -> Result<(), String>;
    fn delete_keyring_key(&self) -> Result<bool, String>;
}

/// Outcome for one removed item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Outcome {
    pub key: String,
    pub what: String,
    pub done: bool,
    pub said: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_yourself: Option<String>,
}

fn shown(p: &Places, path: &Path) -> String {
    crate::other_tools::shown_path(&p.home, path)
}

fn remove_paths(p: &Places, it: &Item, said: &mut Vec<String>) -> bool {
    let mut ok = true;
    for path in &it.paths {
        match remove_path(p, path, &it.keep) {
            Ok(true) => said.push(format!("removed {}", shown(p, path))),
            Ok(false) => {}
            Err(why) => {
                ok = false;
                said.push(format!("left {}: {why}", shown(p, path)));
            }
        }
    }
    ok
}

/// Remove every item in `chosen` categories, in inventory order.
pub fn remove(p: &Places, items: &[Item], chosen: &[Category], hands: &dyn Hands) -> Vec<Outcome> {
    if !home_is_usable(&p.home) {
        return vec![Outcome {
            key: "home".into(),
            what: "Your home folder".into(),
            done: false,
            said: vec![Refused::NoHome.to_string()],
            run_yourself: None,
        }];
    }
    let mut out = Vec::new();
    let mut reload = false;
    for it in items.iter().filter(|i| chosen.contains(&i.category)) {
        let mut said = Vec::new();
        let done = match &it.removal {
            Removal::Paths => remove_paths(p, it, &mut said),
            Removal::UserUnit(unit) => {
                let unit_file = p.user_units().join(unit);
                if there(&unit_file) {
                    if let Err(e) = hands.systemctl(&["disable", "--now", unit]) {
                        said.push(format!("systemctl could not stop {unit}: {e}"));
                    } else {
                        said.push(format!("stopped and disabled {unit}"));
                    }
                }
                let any = it.paths.iter().any(|q| there(q));
                let ok = remove_paths(p, it, &mut said);
                reload |= any;
                ok
            }
            Removal::GnomeExtension => {
                if it.paths.iter().any(|q| there(q))
                    && let Some(bin) = hands.program("gnome-extensions")
                {
                    let argv = vec![
                        bin.display().to_string(),
                        "uninstall".into(),
                        GNOME_EXTENSION.into(),
                    ];
                    match hands.run(&argv) {
                        Ok(()) => said.push(format!("GNOME removed {GNOME_EXTENSION}")),
                        Err(e) => said.push(format!("gnome-extensions: {e}")),
                    }
                }
                remove_paths(p, it, &mut said)
            }
            Removal::KeyringItem => match hands.delete_keyring_key() {
                Ok(true) => {
                    said.push("removed the vault's key from your keyring".into());
                    true
                }
                Ok(false) => true,
                Err(e) => {
                    said.push(format!("the keyring: {e}"));
                    false
                }
            },
        };
        if !said.is_empty() || !done {
            out.push(Outcome {
                key: it.key.clone(),
                what: it.what.clone(),
                done,
                said,
                run_yourself: None,
            });
        }
    }
    if reload {
        let _ = hands.systemctl(&["daemon-reload"]);
    }
    for it in items
        .iter()
        .filter(|i| chosen.contains(&i.category) && !i.keep.is_empty())
    {
        for path in &it.paths {
            if check_path(p, path).is_ok()
                && std::fs::remove_dir(path).is_ok()
                && let Some(o) = out.iter_mut().find(|o| o.key == it.key)
            {
                o.said.push(format!("removed {}", shown(p, path)));
            }
        }
    }
    out
}

/// Every path the inventory names for a standard install, home shown as `~`.
pub fn by_hand() -> Vec<(Category, String, String)> {
    let home = Path::new("/home/person");
    let mut env = BTreeMap::new();
    env.insert("XDG_RUNTIME_DIR".to_string(), "/run/user/1000".to_string());
    let p = Places::standard(home, &env);
    let mut out = Vec::new();
    for it in inventory(&p, &FilesOnly) {
        for path in &it.paths {
            let s = path.display().to_string();
            let s = s
                .strip_prefix("/run/user/1000")
                .map(|r| format!("$XDG_RUNTIME_DIR{r}"))
                .unwrap_or_else(|| shown(&p, path));
            out.push((it.category, s, it.what.clone()));
        }
    }
    out
}

#[cfg(test)]
#[path = "leftovers_tests.rs"]
mod tests;
