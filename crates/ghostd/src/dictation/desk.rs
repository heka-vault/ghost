//! The dictation key in the daemon (ADR 0077 as amended 2026-11-25): the operator's switch
//! ("Hold a key to dictate", Settings › Sound), the key bound through the desktop's shortcut
//! portal and driven through [`KeyMachine`], and what the coordinator types, tidies, shows
//! and mutes with ([`super::Parts`]).
//!
//! - The switch is off until the operator turns it on. Turning it on asks GNOME for the key
//!   (its dialog the first time) and then for typing (a second dialog, the first time); after
//!   that the daemon binds the key quietly at each start.
//! - The key asked for is the first of [`PREFERRED`] that the desktop's own bindings don't
//!   use. Ghost reads those bindings and never writes them; GNOME's dialog lets the operator
//!   pick any key, and Change key opens GNOME's own place for it.
//! - Typing's restore token is a password (ADR 0036): in the vault as [`TYPING_TOKEN`], never
//!   logged.
//! - Escape stops a dictation and keeps nothing (2026-12-09): asked for once (GNOME's third
//!   dialog, at the switch or from Settings › Sound for a key turned on before), then held
//!   only while a dictation can still be dropped ([`PortalEscape`], under its own app id,
//!   [`super::portal::ESCAPE_APP_ID`]); the rest of the time Escape is every app's own.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use futures::StreamExt;
use ghost_api::dictation::{
    ClipboardMode, DICTIONARY_MAX, DictationEscape, DictationInto, DictationKeyBody,
    DictationKeyPort, DictationKeyState, DictationKeyView, DictationLiveView, DictationReason,
    DictationSnippet, DictationState, DictationTerm, DictationTyping, HistoryRetention,
    PerAppStyles, SOUNDS_LIKE_MAX, TERM_MAX, TidySource,
};
use ghost_core::connection::{CLAUDE_CODE, ModelConnection, Target};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};
use zeroize::Zeroizing;

use super::key::{Action, KeyEvent, KeyMachine};
use super::portal::{DIALOG_WAIT, Portal, PortalError, QUIET_WAIT, Shortcuts};
use super::{Escape, Live, Muter, Reviewer, Typer, review, typing};
use crate::daemon::{Daemon, lock};

/// The setting's key in the store.
pub const SETTING: &str = "dictation_key";
/// Typing's restore token in the vault.
/// Typing's restore token in the vault.
pub const TYPING_TOKEN: &str = "GHOST_DICTATION_TYPING";
/// The one-time note that the key exists (it leads to Settings › Sound).
pub const INTRO_KEY: &str = "dictation:key";
pub const INTRO: &str = "You can dictate by holding a key: Ghost types what you say where your \
cursor is. Turn it on in Settings › Sound.";

/// The keys Ghost asks for, in order: the first the desktop doesn't already use.
pub const PREFERRED: [&str; 5] = ["F9", "F10", "F8", "F7", "F6"];

/// The operator's choices, kept in the store. A choice kept before "Tidy with" (`on`, `tidy`
/// and OpenRouter's `tidy_model` only) still reads, and means what it did then
/// ([`Choice::source`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Choice {
    pub on: bool,
    /// The tidy's switch from before "Tidy with": false is off. Kept equal to
    /// `tidy_source != off` once there is a source.
    pub tidy: bool,
    /// "Tidy with"; None until the operator chooses, read by [`Choice::source`].
    pub tidy_source: Option<TidySource>,
    /// The model the tidy asks on OpenRouter; None is [`OPENROUTER_TIDY_MODEL`].
    pub tidy_model: Option<String>,
    /// Claude Code's model for the subscription's tidy (one of [`CLAUDE_CODE_ALIASES`]); None
    /// is Ghost's own model, the fast one when set.
    pub tidy_alias: Option<String>,
    /// How much the tidy may change, 0 (pure dictation) to 100 (rewrite freely); None is
    /// [`review::DEFAULT_LEVEL`] (2026-12-01).
    pub tidy_level: Option<u8>,
    /// Where the key's words go; None is where the cursor is.
    pub into: Option<DictationInto>,
    /// The words Ghost should know, for the tidy ([`dictionary_ok`] keeps them in bounds).
    pub dictionary: Vec<DictationTerm>,
    /// Escape may stop a dictation: GNOME's dialog answered yes (true) or no (false); None is
    /// not asked yet.
    pub escape: Option<bool>,
    /// Clipboard copy policy (`on_fallback`, `always`, `never`).
    pub clipboard_mode: ClipboardMode,
    /// Text-only history retention (`off`, `days7`, `days30`, `forever`).
    pub history_retention: HistoryRetention,
    /// Deterministic voice snippets.
    pub snippets: Vec<DictationSnippet>,
    /// Per-app tidy style buckets and overrides.
    pub styles: PerAppStyles,
}

impl Default for Choice {
    fn default() -> Self {
        Self {
            on: false,
            tidy: true,
            tidy_source: None,
            tidy_model: None,
            tidy_alias: None,
            tidy_level: None,
            into: None,
            dictionary: Vec::new(),
            escape: None,
            clipboard_mode: ClipboardMode::default(),
            history_retention: HistoryRetention::default(),
            snippets: Vec::new(),
            styles: PerAppStyles::default(),
        }
    }
}

impl Choice {
    /// Where the tidy goes. A choice made before "Tidy with" reads as it behaved: off when its
    /// switch was off, OpenRouter when its key is set, else the subscription (Ghost's model).
    pub fn source(&self, openrouter_key: bool) -> TidySource {
        match self.tidy_source {
            Some(s) => s,
            None if !self.tidy => TidySource::Off,
            None if openrouter_key => TidySource::Openrouter,
            None => TidySource::Subscription,
        }
    }

    /// Where the key's words go.
    pub fn dictate_into(&self) -> DictationInto {
        self.into.unwrap_or_default()
    }

    /// The tidy level, 0 to 100.
    pub fn level(&self) -> u8 {
        self.tidy_level.unwrap_or(review::DEFAULT_LEVEL).min(100)
    }

    /// A change from Settings › Sound: the older switch first, then "Tidy with" and its
    /// model, then the level.
    pub fn apply(&mut self, body: &DictationKeyBody) {
        if let Some(l) = body.tidy_level {
            self.tidy_level = Some(l.min(100));
        }
        if let Some(into) = body.into {
            self.into = Some(into);
        }
        if let Some(d) = &body.dictionary {
            self.dictionary = dictionary_ok(d);
        }
        if let Some(mode) = body.clipboard_mode {
            self.clipboard_mode = mode;
        }
        if let Some(ret) = body.history_retention {
            self.history_retention = ret;
        }
        if let Some(snips) = &body.snippets {
            self.snippets = super::snippets::snippets_ok(snips);
        }
        if let Some(styles) = &body.styles {
            self.styles = super::styles::styles_ok(styles);
        }
        if let Some(t) = body.tidy {
            if !t {
                self.tidy_source = Some(TidySource::Off);
            } else if self.tidy_source == Some(TidySource::Off) {
                self.tidy_source = None; // back on as it was before there was a choice
            }
            self.tidy = t;
        }
        let model = body.tidy_model.as_deref().map(str::trim);
        match body.tidy_source {
            Some(source) => {
                self.tidy_source = Some(source);
                self.tidy = source != TidySource::Off;
                match (source, model) {
                    (TidySource::Openrouter, Some(m)) => self.set_openrouter_model(m),
                    (TidySource::Subscription, Some("")) => self.tidy_alias = None,
                    (TidySource::Subscription, Some(m)) if alias_ok(m) => {
                        self.tidy_alias = Some(m.to_string())
                    }
                    _ => {}
                }
            }
            // An older desktop names OpenRouter's model alone.
            None => {
                if let Some(m) = model {
                    self.set_openrouter_model(m);
                }
            }
        }
    }

    fn set_openrouter_model(&mut self, m: &str) {
        if m.is_empty() || m == OPENROUTER_TIDY_MODEL {
            self.tidy_model = None;
        } else if tidy_model_ok(m) {
            self.tidy_model = Some(m.to_string());
        }
    }
}

/// A dictionary within its bounds: each term and sounds-like made one line with no control
/// character ([`super::cleanup::sanitize`]), empty ones and ones over [`TERM_MAX`]
/// characters left out, the same term (any case) kept once, [`SOUNDS_LIKE_MAX`] sounds-likes
/// a term and [`DICTIONARY_MAX`] terms at the most. The operator's own words: they reach the
/// tidy's model inside its instructions, as data.
pub fn dictionary_ok(terms: &[DictationTerm]) -> Vec<DictationTerm> {
    let word = |w: &str| -> Option<String> {
        let w = super::cleanup::sanitize(w);
        (!w.is_empty() && w.chars().count() <= TERM_MAX).then(|| w.to_string())
    };
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    for t in terms {
        let Some(term) = word(&t.term) else { continue };
        if !seen.insert(term.to_lowercase()) {
            continue;
        }
        let sounds_like = t
            .sounds_like
            .iter()
            .filter_map(|w| word(w))
            .take(SOUNDS_LIKE_MAX)
            .collect();
        out.push(DictationTerm { term, sounds_like });
        if out.len() == DICTIONARY_MAX {
            break;
        }
    }
    out
}

/// Claude Code's own names for its models, which `claude --model` takes.
pub const CLAUDE_CODE_ALIASES: [&str; 3] = ["haiku", "sonnet", "opus"];

pub fn alias_ok(m: &str) -> bool {
    CLAUDE_CODE_ALIASES.contains(&m)
}

/// Claude Code asked with `alias`: Ghost's connection with its model replaced when Ghost runs
/// Claude Code, else a Claude Code connection of its own. Its `--model` takes the alias.
pub fn claude_code_target(env: &HashMap<String, String>, alias: &str) -> Target {
    let ghost = ModelConnection::from_env(env);
    if ghost.provider == CLAUDE_CODE {
        let mut t = ghost.target(env);
        t.model = alias.to_string();
        return t;
    }
    let own: HashMap<&str, &str> = [
        ("GHOST_LLM_PROVIDER", CLAUDE_CODE),
        ("GHOST_LLM_MODEL", alias),
    ]
    .into_iter()
    .collect();
    ModelConnection::from_env(&own).target(&own)
}

/// Where the tidy goes for `choice`: OpenRouter with its key, Claude Code with the chosen
/// alias, or Ghost's own model (`ghost`, asked only then). None when the tidy is off or has
/// nothing to go to (OpenRouter without its key, no model set up): the text is typed as read.
pub fn tidy_target(
    choice: &Choice,
    env: &HashMap<String, String>,
    ghost: impl FnOnce() -> Option<Target>,
) -> Option<Target> {
    let openrouter = openrouter_target(env, choice.tidy_model.as_deref());
    match choice.source(openrouter.is_some()) {
        TidySource::Off => None,
        TidySource::Openrouter => openrouter,
        TidySource::Subscription => match choice.tidy_alias.as_deref().filter(|a| alias_ok(a)) {
            Some(alias) => Some(claude_code_target(env, alias)),
            None => ghost(),
        },
    }
}

/// Ghost's own model for the tidy when configured via `GHOST_LLM_*` in `env`.
fn ghost_target(env: &HashMap<String, String>) -> Option<Target> {
    let conn = ModelConnection::from_env(env);
    let target = conn.target(env);
    if target.model.is_empty() {
        return None;
    }
    if target.provider == CLAUDE_CODE
        || !target.api_key.is_empty()
        || matches!(target.provider.as_str(), "ollama" | "lmstudio")
    {
        Some(target)
    } else {
        None
    }
}

/// The password that turns the tidy to OpenRouter (ADR 0078): the same one OpenRouter's
/// sign-in keeps in the vault.
pub const OPENROUTER_KEY: &str = "OPENROUTER_API_KEY";
/// OpenRouter's OpenAI-compatible address.
pub const OPENROUTER_URL: &str = "https://openrouter.ai/api/v1";
/// The tidy's model on OpenRouter unless the operator names another: a small, quick one
/// (listed by OpenRouter's `/api/v1/models` on 2026-11-25).
pub const OPENROUTER_TIDY_MODEL: &str = "anthropic/claude-haiku-5.5";

/// A model id as OpenRouter writes them (`anthropic/claude-haiku-5.5`, `meta-llama/llama-3.1-8b-instruct:nitro`).
pub fn tidy_model_ok(m: &str) -> bool {
    !m.is_empty()
        && m.len() <= 100
        && m.chars()
            .all(|c| c.is_ascii_alphanumeric() || "._:/~-".contains(c))
}

/// Where the tidy goes on OpenRouter, when `env` holds its key: an OpenAI-protocol connection
/// to [`OPENROUTER_URL`] with `model`. None without the key.
pub fn openrouter_target(env: &HashMap<String, String>, model: Option<&str>) -> Option<Target> {
    let key = env.get(OPENROUTER_KEY).filter(|k| !k.trim().is_empty())?;
    let model = model
        .filter(|m| tidy_model_ok(m))
        .unwrap_or(OPENROUTER_TIDY_MODEL);
    let conn_env: HashMap<&str, &str> = [
        ("GHOST_LLM_PROVIDER", "custom"),
        ("GHOST_LLM_PROTOCOL", "openai"),
        ("GHOST_LLM_BASE_URL", OPENROUTER_URL),
        ("GHOST_LLM_PASSWORD", OPENROUTER_KEY),
        ("GHOST_LLM_MODEL", model),
        (OPENROUTER_KEY, key.as_str()),
    ]
    .into_iter()
    .collect();
    let mut target = ModelConnection::from_env(&conn_env).target(&conn_env);
    target.provider = "openrouter".into();
    Some(target)
}

struct Status {
    state: DictationKeyState,
    key: Option<String>,
    typing: DictationTyping,
    /// Escape can't be had on this desktop (no portal, or its app id can't be registered).
    escape_unavailable: bool,
}

/// The bound key: the portal it was bound on, and the loop reading it.
struct Bound {
    portal: Arc<Portal>,
    shortcuts: Shortcuts,
    task: tokio::task::JoinHandle<()>,
}

pub struct KeyDesk {
    d: Weak<Daemon>,
    status: Mutex<Status>,
    choice: Mutex<Choice>,
    bound: tokio::sync::Mutex<Option<Bound>>,
    /// The connection Escape is bound on, registered as its own app id; made at first use.
    escape_portal: tokio::sync::Mutex<Option<Arc<Portal>>>,
    /// A connection for typing alone, when the key isn't bound: typing needs only the
    /// RemoteDesktop portal and its restore token, not the key.
    typing_portal: tokio::sync::Mutex<Option<Arc<Portal>>>,
    /// Serialises typing permission prompts so two RemoteDesktop dialogs never open at once.
    typing_grant: tokio::sync::Mutex<()>,
}

/// Resolve actual typing readiness from the last portal outcome and whether the vault holds
/// a saved restore token: a saved token is ready even when the dictation key is off, while
/// an explicit refusal or unsupported desktop stays reported until retried and granted.
fn resolve_typing(status: DictationTyping, has_token: bool) -> DictationTyping {
    match status {
        DictationTyping::Refused => DictationTyping::Refused,
        DictationTyping::Unavailable => DictationTyping::Unavailable,
        DictationTyping::Allowed | DictationTyping::Unknown => {
            if has_token {
                DictationTyping::Allowed
            } else {
                DictationTyping::Unknown
            }
        }
    }
}

impl KeyDesk {
    pub fn new(d: Weak<Daemon>) -> Arc<Self> {
        Arc::new(Self {
            d,
            status: Mutex::new(Status {
                state: DictationKeyState::Off,
                key: None,
                typing: DictationTyping::Unknown,
                escape_unavailable: false,
            }),
            choice: Mutex::new(Choice::default()),
            bound: tokio::sync::Mutex::new(None),
            escape_portal: tokio::sync::Mutex::new(None),
            typing_portal: tokio::sync::Mutex::new(None),
            typing_grant: tokio::sync::Mutex::new(()),
        })
    }

    fn choice_path(&self) -> Option<PathBuf> {
        Some(self.d.upgrade()?.cfg().dictation_choice_path())
    }

    /// Read the operator's choice and, when the key is on, bind it quietly. At the daemon's
    /// start; a sound left muted by a crash is put back first.
    pub async fn start(self: &Arc<Self>) {
        SinkMute::recover();
        let mut choice = self
            .choice_path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str::<Choice>(&s).ok())
            .unwrap_or_default();
        // GNOME 50 lists no shortcuts on an unbound portal session, even
        // when it has saved Escape. Recover a prior grant without a dialog.
        // Never override a refusal or change a desktop binding.
        if choice.escape.is_none()
            && tokio::task::spawn_blocking(saved_escape)
                .await
                .unwrap_or(false)
        {
            choice.escape = Some(true);
        }
        let on = choice.on;
        let retention = choice.history_retention;
        *lock(&self.choice) = choice;
        if let Some(d) = self.d.upgrade() {
            d.dictation_history().set_retention(retention);
        }
        if on {
            let me = self.clone();
            tokio::spawn(async move {
                for delay in [
                    Duration::ZERO,
                    Duration::from_secs(2),
                    Duration::from_secs(5),
                    Duration::from_secs(10),
                ] {
                    if !delay.is_zero() {
                        tokio::time::sleep(delay).await;
                    }
                    if !me.choice().on {
                        return;
                    }
                    me.enable(false).await;
                    if lock(&me.status).state != DictationKeyState::Failed {
                        return;
                    }
                }
            });
        }
    }

    pub fn choice(&self) -> Choice {
        lock(&self.choice).clone()
    }

    /// The one-time note: while the switch is off, on a desktop not known to lack the portal.
    pub fn intro_note(&self) -> Option<String> {
        let off = !self.choice().on;
        let possible = lock(&self.status).state != DictationKeyState::Unavailable;
        (off && possible).then(|| INTRO.to_string())
    }

    fn save(&self, choice: Choice) {
        *lock(&self.choice) = choice.clone();
        if let Some(path) = self.choice_path()
            && let Err(e) = super::history::write_0600_json(&path, &choice)
        {
            warn!("dictation key: the choice could not be kept ({e})");
        }
    }

    fn set_state(&self, state: DictationKeyState) {
        lock(&self.status).state = state;
    }

    /// Bind the key and, the first time, ask for typing. `asking`: the operator turned the
    /// switch on now, so GNOME's dialogs are expected; at a start it binds quietly.
    async fn enable(self: &Arc<Self>, asking: bool) {
        let mut bound = self.bound.lock().await;
        if bound.is_some() {
            return;
        }
        self.set_state(DictationKeyState::Binding);
        let portal = match Portal::connect().await {
            Ok(p) => Arc::new(p),
            Err(e) => return self.failed(e),
        };
        let preferred = free_key(&taken_keys().await);
        let shortcuts = match portal.bind(preferred).await {
            Ok(s) => s,
            Err(e) => return self.failed(e),
        };
        info!("dictation key: bound");
        {
            let mut st = lock(&self.status);
            st.state = DictationKeyState::Ready;
            st.key = shortcuts.trigger.clone();
        }
        // Typing: asked once, at the switch; after that the token restores it quietly.
        if self.has_typing_token() {
            let mut st = lock(&self.status);
            if st.typing != DictationTyping::Refused && st.typing != DictationTyping::Unavailable {
                st.typing = DictationTyping::Allowed;
            }
        } else if asking && self.choice().dictate_into() == DictationInto::Cursor {
            // Only a no at the dialog is a refusal; a dialog left unanswered, or a failure,
            // leaves it unasked, and GNOME asks again at the first typing.
            let _guard = self.typing_grant.lock().await;
            let result = portal.grant_typing(None).await;
            self.finish_typing_grant(result).await;
        }
        // Escape, the first time (GNOME's third dialog): asked while the operator is at the
        // switch, never in the middle of a dictation.
        if asking && self.choice().escape != Some(true) {
            self.ask_escape().await;
        }
        let task = tokio::spawn(key_loop(
            self.d.clone(),
            portal.clone(),
            shortcuts.session.clone(),
        ));
        *bound = Some(Bound {
            portal,
            shortcuts,
            task,
        });
    }

    fn failed(&self, e: PortalError) {
        let state = match e {
            PortalError::Unavailable => DictationKeyState::Unavailable,
            PortalError::Refused => DictationKeyState::Refused,
            PortalError::Failed(kind) => {
                warn!("dictation key: the desktop's portal failed ({kind})");
                DictationKeyState::Failed
            }
        };
        info!("dictation key: not bound ({state:?})");
        self.set_state(state);
    }

    async fn disable(&self) {
        if let Some(b) = self.bound.lock().await.take() {
            b.task.abort();
            b.portal.unbind(b.shortcuts).await;
        }
        let mut st = lock(&self.status);
        st.state = DictationKeyState::Off;
        st.key = None;
        info!("dictation key: off");
    }

    async fn keep_token(&self, next: Option<String>) -> bool {
        let Some(next) = next else {
            return false;
        };
        let Some(vault) = self.d.upgrade().and_then(|d| d.passwords()) else {
            warn!("dictation key: typing's permission could not be kept; GNOME will ask again");
            return false;
        };
        let next = Zeroizing::new(next);
        let set = tokio::task::spawn_blocking(move || vault.set(TYPING_TOKEN, &next)).await;
        if !matches!(set, Ok(Ok(_))) {
            warn!("dictation key: typing's permission could not be kept; GNOME will ask again");
            return false;
        }
        true
    }

    fn has_typing_token(&self) -> bool {
        self.d
            .upgrade()
            .and_then(|d| d.passwords())
            .is_some_and(|p| p.contains(TYPING_TOKEN))
    }

    fn token(&self) -> Option<Zeroizing<String>> {
        self.d.upgrade()?.passwords()?.value(TYPING_TOKEN)
    }

    /// The bound key's connection, or one of typing's own: typing works with the key off.
    async fn connect_typing_portal(&self) -> Result<Arc<Portal>, PortalError> {
        if let Some(b) = self.bound.lock().await.as_ref() {
            return Ok(b.portal.clone());
        }
        let mut held = self.typing_portal.lock().await;
        if let Some(p) = held.as_ref() {
            return Ok(p.clone());
        }
        let p = Arc::new(Portal::connect().await?);
        *held = Some(p.clone());
        Ok(p)
    }

    /// Actual typing readiness for the view and for spoken field dictation.
    fn typing_state(&self) -> DictationTyping {
        resolve_typing(lock(&self.status).typing, self.has_typing_token())
    }

    /// Whether typing can start with no dialog: its permission was kept and not refused.
    pub fn typing_ready(&self) -> bool {
        self.typing_state() == DictationTyping::Allowed
    }

    fn record_typing_error(&self, e: PortalError) {
        match e {
            PortalError::Refused => {
                info!("dictation typing: permission refused");
                lock(&self.status).typing = DictationTyping::Refused;
            }
            PortalError::Unavailable => {
                info!("dictation typing: remote keyboard portal unavailable");
                lock(&self.status).typing = DictationTyping::Unavailable;
            }
            PortalError::Failed(kind) => {
                info!("dictation typing: not answered ({kind})");
                let mut st = lock(&self.status);
                if st.typing != DictationTyping::Refused {
                    st.typing = DictationTyping::Unknown;
                }
            }
        }
    }

    async fn finish_typing_grant(&self, result: Result<Option<String>, PortalError>) {
        match result {
            Ok(next) => {
                let saved = self.keep_token(next).await;
                if saved && self.has_typing_token() {
                    info!("dictation typing: permission saved");
                    lock(&self.status).typing = DictationTyping::Allowed;
                } else {
                    warn!("dictation typing: permission was granted without a saved restore token");
                    let mut st = lock(&self.status);
                    if st.typing != DictationTyping::Refused {
                        st.typing = DictationTyping::Unknown;
                    }
                }
            }
            Err(e) => self.record_typing_error(e),
        }
    }

    async fn ask_typing_with<F, Fut>(&self, grant: F)
    where
        F: FnOnce(Option<Zeroizing<String>>) -> Fut,
        Fut: std::future::Future<Output = Result<Option<String>, PortalError>>,
    {
        let _guard = self.typing_grant.lock().await;
        if self.typing_ready() {
            return;
        }
        let restore = (lock(&self.status).typing != DictationTyping::Refused)
            .then(|| self.token())
            .flatten();
        let result = grant(restore).await;
        self.finish_typing_grant(result).await;
    }

    /// Ask GNOME for the keyboard-only RemoteDesktop grant without enabling or binding the
    /// dictation key. Nothing is typed and no dictation starts.
    async fn ask_typing(&self) {
        self.ask_typing_with(|restore| async move {
            let portal = self.connect_typing_portal().await?;
            portal
                .grant_typing(restore.as_deref().map(|t| t.as_str()))
                .await
        })
        .await;
    }

    /// Type through the portal, the token rotated.
    async fn type_keysyms(&self, keysyms: &[i32]) -> Result<(), DictationReason> {
        self.type_keysyms_if(keysyms, async { true })
            .await
            .map_err(|_| DictationReason::TypingFailed)
    }

    /// Type through the portal once `before` says yes, the token rotated.
    async fn type_keysyms_if(
        &self,
        keysyms: &[i32],
        before: impl std::future::Future<Output = bool>,
    ) -> Result<(), super::portal::KeysFailed> {
        use super::portal::KeysFailed;
        let portal = self.connect_typing_portal().await.map_err(|e| {
            if e == PortalError::Unavailable {
                lock(&self.status).typing = DictationTyping::Unavailable;
            }
            KeysFailed::NotStarted(e)
        })?;
        let token = self.token();
        match portal
            .type_keysyms_if(keysyms, token.as_deref().map(|t| t.as_str()), before)
            .await
        {
            Ok(next) => {
                self.keep_token(next).await;
                lock(&self.status).typing = if self.has_typing_token() {
                    DictationTyping::Allowed
                } else {
                    DictationTyping::Unknown
                };
                Ok(())
            }
            Err(KeysFailed::Declined(next)) => {
                self.keep_token(next).await;
                Err(KeysFailed::Declined(None))
            }
            Err(e @ KeysFailed::NotStarted(PortalError::Refused)) => {
                lock(&self.status).typing = DictationTyping::Refused;
                Err(e)
            }
            Err(e @ KeysFailed::NotStarted(PortalError::Unavailable)) => {
                lock(&self.status).typing = DictationTyping::Unavailable;
                Err(e)
            }
            Err(e) => Err(e),
        }
    }

    /// Escape's connection, registered as its own app id; its hidden desktop entry is written
    /// first, since the portal registers only an id with one. A portal that has only just seen
    /// the entry is asked again a second later.
    async fn escape_portal(&self) -> Result<Arc<Portal>, PortalError> {
        let mut held = self.escape_portal.lock().await;
        if let Some(p) = held.as_ref() {
            return Ok(p.clone());
        }
        let wrote = tokio::task::spawn_blocking(write_escape_entry)
            .await
            .map_err(|_| PortalError::Failed("entry"))?;
        if let Err(e) = wrote {
            warn!("dictation key: Escape's desktop entry could not be written ({e})");
            return Err(PortalError::Failed("entry"));
        }
        let portal = match Portal::connect_escape().await {
            Ok(p) => p,
            Err(PortalError::Unavailable) => return Err(PortalError::Unavailable),
            Err(_) => {
                tokio::time::sleep(Duration::from_secs(1)).await;
                Portal::connect_escape().await?
            }
        };
        let portal = Arc::new(portal);
        *held = Some(portal.clone());
        Ok(portal)
    }

    /// Ask GNOME to let Escape stop a dictation (its dialog the first time), bind it once and
    /// let it go at once. The answer is kept: a yes, a no, or nothing for a dialog left open or
    /// a failure, which is asked again next time.
    async fn ask_escape(&self) {
        let portal = match self.escape_portal().await {
            Ok(p) => p,
            Err(e) => {
                info!("dictation key: Escape is not available here ({e:?})");
                lock(&self.status).escape_unavailable = true;
                return;
            }
        };
        lock(&self.status).escape_unavailable = false;
        let answer = match portal.bind_escape(DIALOG_WAIT).await {
            Ok(s) => {
                let assigned = s.trigger.is_some();
                portal.unbind(s).await;
                Some(assigned)
            }
            Err(PortalError::Refused) => Some(false),
            Err(e) => {
                info!("dictation key: Escape was not answered ({e:?})");
                None
            }
        };
        if answer.is_some() {
            let mut choice = self.choice();
            choice.escape = answer;
            self.save(choice);
        }
    }

    /// Escape's state for the view.
    fn escape_state(&self) -> DictationEscape {
        if lock(&self.status).escape_unavailable {
            return DictationEscape::Unavailable;
        }
        match self.choice().escape {
            Some(true) => DictationEscape::Allowed,
            Some(false) => DictationEscape::Refused,
            None => DictationEscape::Unknown,
        }
    }

    /// The provider the tidy's words go to, by the operator's choice; None when it is off or
    /// has nothing to go to.
    fn tidy_with(&self, choice: &Choice, env: &HashMap<String, String>) -> Option<String> {
        let _d = self.d.upgrade()?;
        let target = tidy_target(choice, env, || ghost_target(env))?;
        Some(
            ghost_core::connection::provider(&target.provider)
                .map(|p| p.title.to_string())
                .unwrap_or(target.provider),
        )
    }
}

impl KeyDesk {
    pub fn view(&self) -> DictationKeyView {
        let choice = self.choice();
        let env = self.d.upgrade().map(|d| d.env()).unwrap_or_default();
        let openrouter = openrouter_target(&env, None).is_some();
        let source = choice.source(openrouter);
        let ghost = ModelConnection::from_env(&env);
        let on_claude_code = ghost.provider == CLAUDE_CODE;
        let tidy_model = match source {
            TidySource::Off => String::new(),
            TidySource::Openrouter => choice
                .tidy_model
                .clone()
                .unwrap_or_else(|| OPENROUTER_TIDY_MODEL.into()),
            // No alias chosen: Ghost's own model, named when it is one of Claude Code's.
            TidySource::Subscription => choice.tidy_alias.clone().unwrap_or_else(|| {
                let m = ghost.wire_model();
                if on_claude_code && alias_ok(&m) {
                    m
                } else {
                    String::new()
                }
            }),
        };
        let subscription = on_claude_code
            || ghost_core::other_tools::which(ghost_core::other_tools::program::BINARY, &env)
                .is_some();
        let tidy_with = self.tidy_with(&choice, &env);
        let escape = self.escape_state();
        let typing = self.typing_state();
        let st = lock(&self.status);
        DictationKeyView {
            on: choice.on,
            state: st.state,
            key: st.key.clone(),
            typing,
            tidy: source != TidySource::Off,
            tidy_with,
            tidy_source: source,
            tidy_model,
            tidy_model_default: OPENROUTER_TIDY_MODEL.into(),
            openrouter,
            subscription,
            tidy_level: choice.level(),
            into: choice.dictate_into(),
            dictionary: choice.dictionary.clone(),
            escape,
            clipboard_mode: choice.clipboard_mode,
            history_retention: choice.history_retention,
            snippets: choice.snippets.clone(),
            styles: choice.styles.clone(),
        }
    }

    pub async fn set(self: &Arc<Self>, body: DictationKeyBody) -> DictationKeyView {
        let mut choice = self.choice();
        let prev_retention = choice.history_retention;
        choice.apply(&body);
        let turned = body.on.filter(|&on| on != choice.on);
        if let Some(on) = body.on {
            choice.on = on;
        }
        let next_retention = choice.history_retention;
        self.save(choice);
        if next_retention != prev_retention
            && let Some(d) = self.d.upgrade()
        {
            d.dictation_history().set_retention(next_retention);
        }
        let needs_enable =
            body.on == Some(true) && (turned == Some(true) || self.bound.lock().await.is_none());
        if needs_enable {
            self.enable(true).await;
        } else if turned == Some(false) {
            self.disable().await;
        }
        self.view()
    }

    pub async fn change(self: &Arc<Self>) -> DictationKeyView {
        if self.choice().on && self.bound.lock().await.is_none() {
            self.enable(true).await;
        }
        let configured = {
            let b = self.bound.lock().await;
            match b.as_ref() {
                Some(b) => b.portal.configure(&b.shortcuts).await,
                None => Err(PortalError::Unavailable),
            }
        };
        if configured.is_err() {
            info!("dictation key: the desktop has no place to change it from here");
        }
        self.view()
    }

    /// Settings › Sound's Allow, for a key turned on before Escape could stop a dictation, or
    /// after a no: GNOME's dialog.
    pub async fn allow_escape(&self) -> DictationKeyView {
        self.ask_escape().await;
        self.view()
    }

    /// Settings › Sound's Allow typing: ask GNOME for keyboard-only typing permission without
    /// enabling the dictation key or starting dictation.
    pub async fn allow_typing(&self) -> DictationKeyView {
        self.ask_typing().await;
        self.view()
    }
}

/// The control API's side of the key.
pub struct KeyPort(pub Arc<KeyDesk>);

#[async_trait]
impl DictationKeyPort for KeyPort {
    fn view(&self) -> DictationKeyView {
        self.0.view()
    }
    async fn set(&self, body: DictationKeyBody) -> DictationKeyView {
        self.0.set(body).await
    }
    async fn change(&self) -> DictationKeyView {
        self.0.change().await
    }
    async fn escape(&self) -> DictationKeyView {
        self.0.allow_escape().await
    }
    async fn typing(&self) -> DictationKeyView {
        self.0.allow_typing().await
    }
}

/// The key's presses and releases through the hold-or-tap machine into the coordinator.
async fn key_loop(d: Weak<Daemon>, portal: Arc<Portal>, session: zbus::zvariant::OwnedObjectPath) {
    let origin = Instant::now();
    let events = match portal.key_events(session, origin).await {
        Ok(e) => e,
        Err(_) => {
            warn!("dictation key: the key's events could not be followed");
            return;
        }
    };
    tokio::pin!(events);
    let Some(dictation) = d.upgrade().map(|d| d.dictation()) else {
        return;
    };
    let mut decided = dictation.decided();
    // A start that did not record: the machine waits the key out.
    let (unstarted_tx, mut unstarted) = mpsc::unbounded_channel::<()>();
    let mut m = KeyMachine::new();
    loop {
        let tick = m
            .deadline()
            .map(|t| tokio::time::Instant::from_std(origin + t));
        let action = tokio::select! {
            ev = events.next() => match ev {
                Some(ev) => m.on(ev),
                None => {
                    warn!("dictation key: the desktop stopped sending the key");
                    return;
                }
            },
            _ = async { tokio::time::sleep_until(tick.unwrap()).await }, if tick.is_some() => {
                m.on(KeyEvent::Tick(origin.elapsed()))
            }
            changed = decided.changed() => {
                if changed.is_err() {
                    return;
                }
                if m.active() && dictation.state() == DictationState::Idle {
                    m.ended(origin.elapsed()); // the limit, a cancel, a failure
                }
                None
            }
            Some(()) = unstarted.recv() => {
                m.ended(origin.elapsed());
                None
            }
        };
        match action {
            Some(Action::Start) => {
                let dictation = dictation.clone();
                // A voice note is already locked on. Consume this press and
                // its repeats, and only stop the note we actually saw.
                if let Some(generation) = dictation.recording_note() {
                    m.ended(origin.elapsed());
                    tokio::spawn(dictation.finish(Some(generation)));
                    continue;
                }
                let tx = unstarted_tx.clone();
                tokio::spawn(async move {
                    let v = dictation.start_key().await;
                    if v.state != DictationState::Recording {
                        let _ = tx.send(());
                    }
                });
            }
            Some(Action::Stop) => {
                let dictation = dictation.clone();
                tokio::spawn(async move {
                    dictation.stop().await;
                });
            }
            None => {}
        }
    }
}

// --- Escape, while a dictation can still be dropped ----------------------------------------

/// Where Escape's hidden desktop entry goes: `$XDG_DATA_HOME/applications`, or
/// `~/.local/share/applications`.
pub fn escape_entry() -> Option<PathBuf> {
    let data = std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))?;
    Some(
        data.join("applications")
            .join(ghost_core::leftovers::ESCAPE_ENTRY),
    )
}

/// What the entry says: hidden from every list of apps, named for GNOME's Settings ›
/// Keyboard, where Escape's shortcut is listed under it.
pub const ESCAPE_ENTRY_TEXT: &str = "[Desktop Entry]
Type=Application
Name=Ghost: stop dictating
Comment=Lets Escape stop a dictation while Ghost records. Ghost wrote this; ghostd uninstall removes it.
Icon=heka-ghost-desktop
Exec=heka-ghost-desktop
NoDisplay=true
";

/// Write Escape's entry unless it is there as Ghost writes it.
fn write_escape_entry() -> std::io::Result<()> {
    let path = escape_entry().ok_or_else(|| std::io::Error::other("no home folder"))?;
    if std::fs::read_to_string(&path).is_ok_and(|t| t == ESCAPE_ENTRY_TEXT) {
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("desktop.tmp");
    std::fs::write(&tmp, ESCAPE_ENTRY_TEXT)?;
    std::fs::rename(&tmp, &path)
}

/// The longest Escape is held for one dictation past its own limit, should a disarm never
/// come: Escape is never kept from the operator's apps for good.
const ESCAPE_MOST: Duration = Duration::from_secs(60);

/// Escape through the portal: bound in a session opened as a dictation starts and closed as
/// it ends, under its own app id, only once the operator allowed it.
pub struct PortalEscape {
    pub desk: Weak<KeyDesk>,
    armed: Mutex<Option<(u64, CancellationToken)>>,
}

impl PortalEscape {
    pub fn new(desk: Weak<KeyDesk>) -> Self {
        Self {
            desk,
            armed: Mutex::new(None),
        }
    }
}

impl Escape for PortalEscape {
    fn arm(&self, generation: u64) {
        let Some(desk) = self.desk.upgrade() else {
            return;
        };
        if desk.choice().escape != Some(true) {
            return;
        }
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let stop = CancellationToken::new();
        if let Some((_, old)) = lock(&self.armed).replace((generation, stop.clone())) {
            old.cancel();
        }
        rt.spawn(hold_escape(self.desk.clone(), generation, stop));
    }

    fn disarm(&self, generation: u64) {
        let mut armed = lock(&self.armed);
        if armed.as_ref().is_some_and(|(g, _)| *g == generation)
            && let Some((_, stop)) = armed.take()
        {
            stop.cancel();
        }
    }
}

/// Hold Escape for `generation` until `stop`, a press, or [`ESCAPE_MOST`] past the limit. The
/// session it opens is always closed here, whatever happens: the bind is never dropped half
/// made (it has its own bound), and only the wait after it is cut short.
async fn hold_escape(desk: Weak<KeyDesk>, generation: u64, stop: CancellationToken) {
    let (portal, dictation) = {
        let Some(k) = desk.upgrade() else {
            return;
        };
        let Some(dictation) = k.d.upgrade().map(|d| d.dictation()) else {
            return;
        };
        match k.escape_portal().await {
            Ok(p) => (p, dictation),
            Err(e) => {
                info!("dictation: Escape could not be held ({e:?})");
                return;
            }
        }
    };
    let shortcuts = match portal.bind_escape(QUIET_WAIT).await {
        Ok(s) => s,
        Err(e) => {
            info!("dictation: Escape could not be held ({e:?})");
            return;
        }
    };
    // A successful portal response can still contain an unassigned key.
    // Offer Allow again instead of reporting that Escape works.
    if shortcuts.trigger.is_none()
        && !stop.is_cancelled()
        && let Some(k) = desk.upgrade()
    {
        lock(&k.choice).escape = None;
    }
    if shortcuts.trigger.is_some()
        && !stop.is_cancelled()
        && let Ok(events) = portal
            .escape_events(shortcuts.session.clone(), Instant::now())
            .await
    {
        tokio::pin!(events);
        let most = tokio::time::sleep(super::LIMIT + ESCAPE_MOST);
        tokio::pin!(most);
        loop {
            tokio::select! {
                _ = stop.cancelled() => break,
                _ = &mut most => break,
                ev = events.next() => match ev {
                    Some(KeyEvent::Down(_)) => {
                        info!("dictation: Escape pressed");
                        tokio::spawn(async move {
                            dictation.escape(generation).await;
                        });
                        break;
                    }
                    Some(_) => {}
                    None => break,
                },
            }
        }
    }
    portal.unbind(shortcuts).await;
}

// --- which keys the desktop already uses --------------------------------------------------

/// The bare keys (no modifier) in `gsettings` output: every quoted binding without `<`.
pub fn bare_keys(output: &str) -> HashSet<String> {
    let mut out = HashSet::new();
    for part in output.split('\'').skip(1).step_by(2) {
        let b = part.trim();
        if !b.is_empty() && !b.contains('<') {
            out.insert(b.to_string());
        }
    }
    out
}

/// The first of [`PREFERRED`] not in `taken`, or the first of them when every one is.
pub fn free_key(taken: &HashSet<String>) -> &'static str {
    PREFERRED
        .iter()
        .find(|k| !taken.contains(**k))
        .copied()
        .unwrap_or(PREFERRED[0])
}

fn gsettings(args: &[&str]) -> String {
    std::process::Command::new("gsettings")
        .args(args)
        .env_clear()
        .envs(crate::passwords::child_env())
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

fn saved_escape() -> bool {
    let schema = format!(
        "org.gnome.settings-daemon.global-shortcuts.application:/org/gnome/settings-daemon/global-shortcuts/{}/",
        super::portal::ESCAPE_APP_ID
    );
    let saved = gsettings(&["get", &schema, "shortcuts"]);
    escape_assigned(&saved)
}

fn escape_assigned(saved: &str) -> bool {
    saved
        .split("('cancel',")
        .nth(1)
        .and_then(|entry| entry.split("})").next())
        .is_some_and(|entry| entry.contains("'shortcuts': <['Escape']>"))
}

/// The bare keys GNOME's own bindings use: the window manager's, the shell's, the media
/// keys' and the operator's custom shortcuts. Read with `gsettings`, never written; nothing
/// when it isn't there.
async fn taken_keys() -> HashSet<String> {
    tokio::task::spawn_blocking(|| {
        let mut all = String::new();
        for schema in [
            "org.gnome.desktop.wm.keybindings",
            "org.gnome.shell.keybindings",
            "org.gnome.mutter.keybindings",
            "org.gnome.settings-daemon.plugins.media-keys",
        ] {
            all.push_str(&gsettings(&["list-recursively", schema]));
        }
        let customs = gsettings(&[
            "get",
            "org.gnome.settings-daemon.plugins.media-keys",
            "custom-keybindings",
        ]);
        for path in customs.split('\'').skip(1).step_by(2) {
            let schema =
                format!("org.gnome.settings-daemon.plugins.media-keys.custom-keybinding:{path}");
            all.push_str(&gsettings(&["get", &schema, "binding"]));
        }
        bare_keys(&all)
    })
    .await
    .unwrap_or_default()
}

// --- what the coordinator uses ------------------------------------------------------------

/// Types through the key's portal.
pub struct PortalTyper(pub Weak<KeyDesk>);

#[async_trait]
impl Typer for PortalTyper {
    async fn type_text(&self, text: &str) -> Result<(), DictationReason> {
        let desk = self.0.upgrade().ok_or(DictationReason::TypingFailed)?;
        let keysyms: Vec<i32> = text.chars().filter_map(typing::keysym).collect();
        desk.type_keysyms(&keysyms).await
    }

    fn ready(&self) -> bool {
        self.0.upgrade().is_some_and(|d| d.typing_ready())
    }

    /// The field is checked once the session has started, after any dialog GNOME showed,
    /// and before the first key.
    async fn type_once(&self, text: &str, still_there: super::Check<'_>) -> super::TypeOnce {
        use super::TypeOnce;
        use super::portal::KeysFailed;
        let Some(desk) = self.0.upgrade() else {
            return TypeOnce::Failed { partial: false };
        };
        let keysyms: Vec<i32> = text.chars().filter_map(typing::keysym).collect();
        match desk.type_keysyms_if(&keysyms, still_there()).await {
            Ok(()) => TypeOnce::Typed,
            Err(KeysFailed::Declined(_)) => TypeOnce::Moved,
            Err(KeysFailed::NotStarted(_)) => TypeOnce::Failed { partial: false },
            Err(KeysFailed::Stopped(_)) => TypeOnce::Failed { partial: true },
        }
    }
}

/// The operator's model for the tidy, by their switch and level.
pub struct ModelReviewer {
    pub d: Weak<Daemon>,
    pub desk: Weak<KeyDesk>,
}

impl ModelReviewer {
    /// Where the tidy goes now, by the operator's "Tidy with" (ADR 0078): OpenRouter, Claude
    /// Code with the model they chose, or Ghost's own model.
    fn target(&self) -> Option<(ghost_core::connection::Target, HashMap<String, String>)> {
        let choice = self.desk.upgrade()?.choice();
        let d = self.d.upgrade()?;
        let env = d.env();
        let target = tidy_target(&choice, &env, || ghost_target(&env))?;
        Some((target, env))
    }
}

#[async_trait]
impl Reviewer for ModelReviewer {
    fn level(&self) -> u8 {
        self.desk
            .upgrade()
            .map(|k| k.choice().level())
            .unwrap_or(review::DEFAULT_LEVEL)
    }

    /// Claude Code's program, started as the recording begins with the level's instructions:
    /// its start, most of a cold tidy's time, overlaps the speaking. Other models answer
    /// over HTTP and have nothing to start.
    async fn warm(&self, level: u8) -> Option<review::Warmed> {
        let system = review::system_with(level, &self.desk.upgrade()?.choice().dictionary)?;
        let (target, env) = self.target()?;
        let cc = crate::daemon::claude_code_for(&target, &env)?;
        let ready = cc.ready(&system).await.ok()?;
        Some(Box::new(ready))
    }

    async fn review(
        &self,
        text: &str,
        level: u8,
        warm: Option<review::Warmed>,
    ) -> Option<Zeroizing<String>> {
        let system = review::system_with(level, &self.desk.upgrade()?.choice().dictionary)?;
        if let Some(ready) = warm.and_then(|w| w.downcast::<ghost_llm::claude_code::Ready>().ok()) {
            return ready.answer(text).await.ok().map(Zeroizing::new);
        }
        let (target, env) = self.target()?;
        // The same budget and guard-rails apply to each source.
        let answer = if let Some(cc) = crate::daemon::claude_code_for(&target, &env) {
            cc.complete(&system, text).await.ok()
        } else {
            let model = ghost_llm::model::shared(&target).ok()?;
            model.complete(&system, text, review::MAX_TOKENS).await.ok()
        };
        answer.map(Zeroizing::new)
    }
}

/// The live view to the operator's desktop only (its own channel, not the bus).
pub struct DeskLive(pub Weak<Daemon>);

impl Live for DeskLive {
    fn available(&self) -> bool {
        self.0
            .upgrade()
            .is_some_and(|d| d.state.has_dictation_composer())
    }

    fn show(&self, view: DictationLiveView) {
        if let Some(d) = self.0.upgrade() {
            d.state.publish_dictation(&view);
        }
    }
}

/// What a session does to the music, for a dictation too (the operator, 2026-12-01: "when I
/// press F9 now, Spotify does not pause"): the players that are playing are paused as the
/// recording begins and played again as it ends, through the session's own port
/// ([`crate::players::PlayersPort`], MPRIS) and by the same switch (`GHOST_PAUSE_PLAYERS`),
/// around the muter it wraps. The mute stays: it silences what is not a player.
///
/// One task takes the orders in the order they were given, so a pause never passes its
/// resume however short the dictation. A session open as the dictation ends keeps the
/// players paused: they are on the port's own list, and the session's end plays them.
pub struct PausePlayers {
    inner: Arc<dyn Muter>,
    tx: mpsc::UnboundedSender<bool>,
    waiting: Mutex<Option<PlayerOrders>>,
}

/// The orders not yet taken up, with what carries them out: moved into the task at the
/// first order, which is always given on the runtime.
struct PlayerOrders {
    rx: mpsc::UnboundedReceiver<bool>,
    players: Arc<dyn crate::players::PlayersPort>,
    /// The operator's switch, read at each order.
    on: Arc<dyn Fn() -> bool + Send + Sync>,
    /// A session is open: its end resumes the players, not the dictation's.
    in_session: Arc<dyn Fn() -> bool + Send + Sync>,
}

impl PausePlayers {
    pub fn new(
        inner: Arc<dyn Muter>,
        players: Arc<dyn crate::players::PlayersPort>,
        on: Arc<dyn Fn() -> bool + Send + Sync>,
        in_session: Arc<dyn Fn() -> bool + Send + Sync>,
    ) -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        Self {
            inner,
            tx,
            waiting: Mutex::new(Some(PlayerOrders {
                rx,
                players,
                on,
                in_session,
            })),
        }
    }

    /// `pause`: true as the recording begins, false as it ends.
    fn order(&self, pause: bool) {
        let _ = self.tx.send(pause);
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            return; // off the runtime: taken up with the next order given on it
        };
        let Some(mut o) = lock(&self.waiting).take() else {
            return;
        };
        rt.spawn(async move {
            while let Some(pause) = o.rx.recv().await {
                if !(o.on)() {
                    continue;
                }
                if pause {
                    o.players.pause_playing().await;
                } else if !(o.in_session)() {
                    o.players.resume().await;
                }
            }
        });
    }
}

impl Muter for PausePlayers {
    fn mute(&self) {
        self.order(true);
        self.inner.mute();
    }
    fn restore(&self) {
        self.inner.restore();
        self.order(false);
    }
    fn chime_then_mute(&self, chime: super::Chime) {
        self.order(true);
        self.inner.chime_then_mute(chime);
    }
    fn chime(&self, chime: super::Chime) {
        self.inner.chime(chime);
    }
}

/// The default output muted with `pactl` while recording and its earlier state put back, on
/// one worker thread so a mute and its restore never pass each other. What it changed is
/// kept in a file in the runtime folder, so a crash's mute is put back at the next start.
pub struct SinkMute {
    tx: std::sync::mpsc::Sender<MuteOrder>,
}

/// What the mute's thread does next, in the order asked.
enum MuteOrder {
    /// Play the chime to its end (when there is one), then mute.
    Mute(Option<super::Chime>),
    Restore,
    /// Play a chime to its end, after whatever was asked before it.
    Play(super::Chime),
}

#[derive(Serialize, Deserialize)]
struct Muted {
    sink: String,
}

impl SinkMute {
    fn state_file() -> std::path::PathBuf {
        let runtime = std::env::var_os("XDG_RUNTIME_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        runtime.join("ghost").join("dictation-mute.json")
    }

    fn pactl(args: &[&str]) -> Option<String> {
        std::process::Command::new("pactl")
            .args(args)
            .env_clear()
            .envs(crate::passwords::child_env())
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    }

    pub fn new() -> Self {
        let (tx, rx) = std::sync::mpsc::channel::<MuteOrder>();
        std::thread::Builder::new()
            .name("ghost-dictation-mute".into())
            .spawn(move || {
                while let Ok(order) = rx.recv() {
                    match order {
                        MuteOrder::Mute(chime) => {
                            if let Some(chime) = chime {
                                chime();
                            }
                            Self::mute_now();
                        }
                        MuteOrder::Restore => Self::restore_now(),
                        MuteOrder::Play(chime) => chime(),
                    }
                }
            })
            .ok();
        Self { tx }
    }

    fn mute_now() {
        let Some(sink) = Self::pactl(&["get-default-sink"]).filter(|s| !s.is_empty()) else {
            return;
        };
        let was = Self::pactl(&["get-sink-mute", &sink]).unwrap_or_default();
        if was.contains("yes") {
            return; // already muted: nothing to put back
        }
        let file = Self::state_file();
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(s) = serde_json::to_string(&Muted { sink: sink.clone() }) {
            let _ = std::fs::write(&file, s);
        }
        let _ = Self::pactl(&["set-sink-mute", &sink, "1"]);
    }

    fn restore_now() {
        let file = Self::state_file();
        let Some(m) = std::fs::read_to_string(&file)
            .ok()
            .and_then(|s| serde_json::from_str::<Muted>(&s).ok())
        else {
            return;
        };
        let _ = Self::pactl(&["set-sink-mute", &m.sink, "0"]);
        let _ = std::fs::remove_file(&file);
    }

    /// A mute a crash left: put back.
    pub fn recover() {
        if Self::state_file().exists() {
            info!("dictation: putting back the sound a stopped Ghost left muted");
            Self::restore_now();
        }
    }
}

impl Default for SinkMute {
    fn default() -> Self {
        Self::new()
    }
}

impl Muter for SinkMute {
    fn mute(&self) {
        let _ = self.tx.send(MuteOrder::Mute(None));
    }
    fn restore(&self) {
        let _ = self.tx.send(MuteOrder::Restore);
    }
    fn chime_then_mute(&self, chime: super::Chime) {
        let _ = self.tx.send(MuteOrder::Mute(Some(chime)));
    }
    fn chime(&self, chime: super::Chime) {
        let _ = self.tx.send(MuteOrder::Play(chime));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_saved_cancel_shortcut_restores_escape() {
        assert!(escape_assigned(
            "[('cancel', {'shortcuts': <['Escape']>, 'description': <'Stop dictating'>})]"
        ));
        assert!(!escape_assigned("@a(sa{sv}) []"));
        assert!(!escape_assigned(
            "[('cancel', {'shortcuts': <['F9']>}), ('other', {'shortcuts': <['Escape']>})]"
        ));
    }

    #[test]
    fn the_first_bare_key_gnome_does_not_bind_is_asked_for() {
        let out = "org.gnome.desktop.wm.keybindings close ['<Alt>F4']\n\
                   org.gnome.settings-daemon.plugins.media-keys screenshot ['Print']\n\
                   org.gnome.desktop.wm.keybindings toggle-fullscreen ['F11', '<Super>Up']\n\
                   'F9'\n\
                   org.gnome.desktop.wm.keybindings minimize @as []\n";
        let keys = bare_keys(out);
        assert!(keys.contains("Print"));
        assert!(keys.contains("F11"));
        assert!(keys.contains("F9"));
        assert!(!keys.iter().any(|k| k.contains('<')), "{keys:?}");
        let none = HashSet::new();
        assert_eq!(free_key(&none), "F9");
        let f9: HashSet<String> = ["F9".to_string()].into();
        assert_eq!(free_key(&f9), "F10");
        let all: HashSet<String> = PREFERRED.iter().map(|s| s.to_string()).collect();
        assert_eq!(free_key(&all), "F9", "GNOME's dialog settles it then");
    }

    #[derive(Default)]
    struct Played(Mutex<Vec<&'static str>>);

    impl crate::players::PlayersPort for Played {
        fn pause_playing(&self) -> futures::future::BoxFuture<'_, ()> {
            Box::pin(async {
                // A player that is slow to answer: the resume still comes after it.
                tokio::time::sleep(std::time::Duration::from_millis(30)).await;
                self.0.lock().unwrap().push("pause");
            })
        }
        fn resume(&self) -> futures::future::BoxFuture<'_, ()> {
            Box::pin(async {
                self.0.lock().unwrap().push("resume");
            })
        }
    }

    fn players(on: bool, in_session: bool) -> (PausePlayers, Arc<Played>) {
        let played = Arc::new(Played::default());
        let p = PausePlayers::new(
            Arc::new(super::super::NoMute),
            played.clone(),
            Arc::new(move || on),
            Arc::new(move || in_session),
        );
        (p, played)
    }

    async fn settled(played: &Played, n: usize) -> Vec<&'static str> {
        for _ in 0..100 {
            if played.0.lock().unwrap().len() >= n {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
        played.0.lock().unwrap().clone()
    }

    #[tokio::test]
    async fn a_dictation_pauses_the_players_and_plays_them_again_in_that_order() {
        let (p, played) = players(true, false);
        p.chime_then_mute(Box::new(|| {}));
        p.restore(); // a tap: the stop comes before the pause has answered
        assert_eq!(settled(&played, 2).await, ["pause", "resume"]);
        p.mute();
        p.restore();
        assert_eq!(
            settled(&played, 4).await,
            ["pause", "resume", "pause", "resume"]
        );
        // A session open at the end keeps them paused; the switch off touches nothing.

        let (p, played) = players(true, true);
        p.mute();
        p.restore();
        assert_eq!(settled(&played, 1).await, ["pause"]);
        let (p, played) = players(false, false);
        p.mute();
        p.restore();
        assert!(settled(&played, 1).await.is_empty());
    }

    #[test]
    fn a_dictionary_is_kept_within_its_bounds_and_on_one_line() {
        let term = |t: &str, s: &[&str]| DictationTerm {
            term: t.into(),
            sounds_like: s.iter().map(|w| w.to_string()).collect(),
        };
        let long = "x".repeat(TERM_MAX + 1);
        let kept = dictionary_ok(&[
            term(
                " Parakeet\n",
                &["pair of keet", "", &long, "a", "b", "c", "d", "e"],
            ),
            term("parakeet", &[]),
            term("", &["nothing"]),
            term(&long, &[]),
            term("ghostd\u{1b}[31m", &[]),
        ]);
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[0].term, "Parakeet");
        assert_eq!(kept[0].sounds_like, ["pair of keet", "a", "b", "c", "d"]);
        assert_eq!(kept[1].term, "ghostd[31m");
        let many: Vec<DictationTerm> = (0..DICTIONARY_MAX + 20)
            .map(|i| term(&format!("term{i}"), &[]))
            .collect();
        assert_eq!(dictionary_ok(&many).len(), DICTIONARY_MAX);
    }

    #[test]
    fn the_switch_is_off_the_words_go_to_the_cursor_and_the_tidy_is_polished_until_set() {
        assert_eq!(
            Choice::default(),
            Choice {
                on: false,
                tidy: true,
                tidy_source: None,
                tidy_model: None,
                tidy_alias: None,
                tidy_level: None,
                into: None,
                dictionary: Vec::new(),
                escape: None,
                clipboard_mode: ClipboardMode::OnFallback,
                history_retention: HistoryRetention::Days7,
                snippets: Vec::new(),
                styles: PerAppStyles::default(),
            }
        );
        let old: Choice = serde_json::from_str("{}").unwrap();
        assert_eq!(old, Choice::default());
        let before: Choice = serde_json::from_str(r#"{"on":true,"tidy":false}"#).unwrap();
        assert_eq!(before.tidy_model, None);
        // The words go where the cursor is until the operator chooses Ghost's window.

        let mut c = Choice::default();
        assert_eq!(c.dictate_into(), DictationInto::Cursor);
        c.apply(&DictationKeyBody {
            into: Some(DictationInto::Ghost),
            ..DictationKeyBody::default()
        });
        assert_eq!(c.dictate_into(), DictationInto::Ghost);
        // A change that doesn't name it keeps it, and an older choice reads as the cursor.
        c.apply(&DictationKeyBody {
            tidy_level: Some(50),
            ..DictationKeyBody::default()
        });
        assert_eq!(c.dictate_into(), DictationInto::Ghost);
        let old: Choice = serde_json::from_str(r#"{"on":true,"tidy":true}"#).unwrap();
        assert_eq!(old.dictate_into(), DictationInto::Cursor);
        assert!(old.dictionary.is_empty());

        // The tidy level is polished until set, and kept within 100.

        let mut c = Choice::default();
        assert_eq!(c.level(), review::DEFAULT_LEVEL);
        c.apply(&DictationKeyBody {
            tidy_level: Some(0),
            ..DictationKeyBody::default()
        });
        assert_eq!(c.level(), 0);
        c.apply(&DictationKeyBody {
            tidy_level: Some(250),
            ..DictationKeyBody::default()
        });
        assert_eq!(c.level(), 100);
        // A change that doesn't name the level keeps it.
        c.apply(&DictationKeyBody {
            tidy: Some(true),
            ..DictationKeyBody::default()
        });
        assert_eq!(c.level(), 100);
        // A choice kept before there was a level reads as the default.
        let old: Choice = serde_json::from_str(r#"{"on":true,"tidy":true}"#).unwrap();
        assert_eq!(old.level(), review::DEFAULT_LEVEL);
    }

    #[test]
    fn a_choice_kept_before_tidy_with_reads_as_it_behaved() {
        let read = |json: &str| serde_json::from_str::<Choice>(json).unwrap();
        // Off stays off, with the key or without.
        let off = read(r#"{"on":true,"tidy":false}"#);
        assert_eq!(off.source(true), TidySource::Off);
        assert_eq!(off.source(false), TidySource::Off);
        // On: OpenRouter when its key is set, else the subscription.
        let on = read(r#"{"on":true,"tidy":true,"tidy_model":"google/gemini-3.5-flash-lite"}"#);
        assert_eq!(on.source(true), TidySource::Openrouter);
        assert_eq!(on.source(false), TidySource::Subscription);
        assert_eq!(
            on.tidy_model.as_deref(),
            Some("google/gemini-3.5-flash-lite")
        );
        // A choice made is kept as made, whatever the key.
        let chosen = read(r#"{"tidy":true,"tidy_source":"subscription","tidy_alias":"sonnet"}"#);
        assert_eq!(chosen.source(true), TidySource::Subscription);
        assert_eq!(chosen.tidy_alias.as_deref(), Some("sonnet"));
        // And it goes back into the store the way it came out.
        let json = serde_json::to_string(&chosen).unwrap();
        assert!(json.contains(r#""tidy_source":"subscription""#), "{json}");
        assert_eq!(read(&json), chosen);
    }

    #[test]
    fn tidy_with_is_set_from_settings_and_the_older_switch_still_works() {
        let body = |source: Option<TidySource>, model: Option<&str>| DictationKeyBody {
            tidy_source: source,
            tidy_model: model.map(String::from),
            ..Default::default()
        };
        let mut c = Choice::default();
        c.apply(&body(Some(TidySource::Subscription), Some("haiku")));
        assert_eq!(
            (c.tidy_source, c.tidy, c.tidy_alias.as_deref()),
            (Some(TidySource::Subscription), true, Some("haiku"))
        );
        // Not one of Claude Code's names: kept as it was.
        c.apply(&body(Some(TidySource::Subscription), Some("gpt-6")));
        assert_eq!(c.tidy_alias.as_deref(), Some("haiku"));
        c.apply(&body(
            Some(TidySource::Openrouter),
            Some("meta-llama/llama-3.1-8b-instruct:nitro"),
        ));
        assert_eq!(c.source(false), TidySource::Openrouter);
        assert_eq!(
            c.tidy_model.as_deref(),
            Some("meta-llama/llama-3.1-8b-instruct:nitro")
        );
        assert_eq!(
            c.tidy_alias.as_deref(),
            Some("haiku"),
            "each source keeps its own model"
        );
        c.apply(&body(Some(TidySource::Openrouter), Some("")));
        assert_eq!(c.tidy_model, None, "empty is the default");
        c.apply(&body(Some(TidySource::Off), None));
        assert_eq!((c.source(true), c.tidy), (TidySource::Off, false));
        // The older switch: on again is as before there was a choice.
        c.apply(&DictationKeyBody {
            tidy: Some(true),
            ..Default::default()
        });
        assert_eq!((c.tidy_source, c.tidy), (None, true));
        c.apply(&DictationKeyBody {
            tidy: Some(false),
            ..Default::default()
        });
        assert_eq!(c.source(false), TidySource::Off);
        // An older desktop naming OpenRouter's model alone changes only that.
        let mut c = Choice::default();
        c.apply(&body(None, Some("google/gemini-3.8-flash")));
        assert_eq!(
            (c.tidy_source, c.tidy_model.as_deref()),
            (None, Some("google/gemini-3.8-flash"))
        );
    }

    #[test]
    fn the_tidy_goes_where_the_choice_says() {
        let key = (
            OPENROUTER_KEY.to_string(),
            "sk-or-fixture-0123456789".to_string(),
        );
        let with_key: HashMap<String, String> = [key.clone()].into();
        let no_key: HashMap<String, String> = HashMap::new();
        let on_cc: HashMap<String, String> = [
            key,
            ("GHOST_LLM_PROVIDER".to_string(), CLAUDE_CODE.to_string()),
            ("GHOST_LLM_MODEL".to_string(), "opus".to_string()),
            ("GHOST_LLM_TIMEOUT_SECS".to_string(), "40".to_string()),
        ]
        .into();
        let ghosts = || {
            let env: HashMap<&str, &str> = [
                ("GHOST_LLM_PROVIDER", "anthropic"),
                ("ANTHROPIC_API_KEY", "x"),
            ]
            .into();
            Some(ModelConnection::from_env(&env).target(&env))
        };
        let never = || -> Option<Target> { panic!("Ghost's own model is not asked") };
        let choice = |source: Option<TidySource>, alias: Option<&str>| Choice {
            tidy_source: source,
            tidy_alias: alias.map(String::from),
            ..Choice::default()
        };

        // Off: nowhere.
        assert!(tidy_target(&choice(Some(TidySource::Off), None), &with_key, never).is_none());
        // OpenRouter: with its key only; without it, the text as read, never another model.
        let t = tidy_target(
            &choice(Some(TidySource::Openrouter), None),
            &with_key,
            never,
        )
        .unwrap();
        assert_eq!(
            (t.provider.as_str(), t.model.as_str()),
            ("openrouter", OPENROUTER_TIDY_MODEL)
        );
        assert!(tidy_target(&choice(Some(TidySource::Openrouter), None), &no_key, never).is_none());
        // The subscription with a chosen model: Claude Code with that alias, even beside
        // OpenRouter's key and when Ghost's model is another provider.
        let t = tidy_target(
            &choice(Some(TidySource::Subscription), Some("haiku")),
            &with_key,
            never,
        )
        .unwrap();
        assert_eq!(
            (t.provider.as_str(), t.model.as_str()),
            (CLAUDE_CODE, "haiku")
        );
        // When Ghost runs Claude Code: its connection, the model replaced.
        let t = tidy_target(
            &choice(Some(TidySource::Subscription), Some("sonnet")),
            &on_cc,
            never,
        )
        .unwrap();
        assert_eq!(
            (t.provider.as_str(), t.model.as_str(), t.timeout_secs),
            (CLAUDE_CODE, "sonnet", Some(40.0))
        );
        // No model chosen: Ghost's own.
        let t = tidy_target(
            &choice(Some(TidySource::Subscription), None),
            &with_key,
            ghosts,
        )
        .unwrap();
        assert_eq!(t.provider, "anthropic");
        assert!(
            tidy_target(
                &choice(Some(TidySource::Subscription), None),
                &no_key,
                || None
            )
            .is_none()
        );
        // A choice kept from before: OpenRouter with the key, Ghost's model without.
        assert_eq!(
            tidy_target(&choice(None, None), &with_key, never)
                .unwrap()
                .provider,
            "openrouter"
        );
        assert_eq!(
            tidy_target(&choice(None, None), &no_key, ghosts)
                .unwrap()
                .provider,
            "anthropic"
        );
        // An alias that isn't one is never put on the program's command line.
        assert_eq!(
            tidy_target(
                &choice(Some(TidySource::Subscription), Some("--dangerous")),
                &no_key,
                ghosts
            )
            .unwrap()
            .provider,
            "anthropic"
        );
        // OpenRouter only with its key, and a model id that is one.

        let none: HashMap<String, String> = HashMap::new();
        assert!(openrouter_target(&none, None).is_none());
        let blank: HashMap<String, String> = [(OPENROUTER_KEY.to_string(), " ".to_string())].into();
        assert!(openrouter_target(&blank, None).is_none());
        let env: HashMap<String, String> = [
            (
                OPENROUTER_KEY.to_string(),
                "sk-or-fixture-0123456789".to_string(),
            ),
            ("GHOST_LLM_PROVIDER".to_string(), "anthropic".to_string()),
        ]
        .into();
        let t = openrouter_target(&env, None).unwrap();
        assert_eq!(t.provider, "openrouter");
        assert_eq!(t.base_url, OPENROUTER_URL);
        assert_eq!(t.protocol, ghost_core::connection::Protocol::Openai);
        assert_eq!(t.model, OPENROUTER_TIDY_MODEL);
        assert_eq!(t.api_key.as_str(), "sk-or-fixture-0123456789");
        let t = openrouter_target(&env, Some("meta-llama/llama-3.1-8b-instruct:nitro")).unwrap();
        assert_eq!(t.model, "meta-llama/llama-3.1-8b-instruct:nitro");
        // A model id that isn't one falls back to the default, never onto the wire.
        let t = openrouter_target(&env, Some("x\nAuthorization: y")).unwrap();
        assert_eq!(t.model, OPENROUTER_TIDY_MODEL);
        assert!(!tidy_model_ok("has space"));
        assert!(tidy_model_ok("~anthropic/claude-haiku-latest"));
    }

    #[test]
    fn resolve_typing_reflects_saved_token_refusal_and_unavailable() {
        use DictationTyping::*;
        for (was, saved, now) in [
            (Unknown, false, Unknown),
            (Unknown, true, Allowed),
            (Allowed, true, Allowed),
            (Allowed, false, Unknown),
            (Refused, false, Refused),
            (Refused, true, Refused),
            (Unavailable, false, Unavailable),
            (Unavailable, true, Unavailable),
        ] {
            assert_eq!(resolve_typing(was, saved), now, "{was:?} {saved}");
        }
    }

    fn desk_with_vault(
        tmp: &std::path::Path,
        locked: bool,
    ) -> (
        Arc<Daemon>,
        Arc<KeyDesk>,
        Arc<ghost_core::passwords::Passwords>,
    ) {
        let ring = Arc::new(ghost_core::passwords::MemoryKeyring::new());
        let vault_path = tmp.join("passwords.vault");
        if locked {
            let seeded = ghost_core::passwords::Passwords::new(vault_path.clone(), ring.clone());
            assert!(seeded.open());
            seeded.set("DUMMY_KEY", "x").unwrap();
            ring.set_locked(true);
        }
        let vault = Arc::new(ghost_core::passwords::Passwords::new(vault_path, ring));
        assert_eq!(vault.open(), !locked);
        let d = crate::daemon::tests::daemon(tmp);
        d.attach_passwords(vault.clone());
        let desk = d.dictation_key();
        (d, desk, vault)
    }

    #[tokio::test]
    async fn allow_typing_saves_token_and_readies_spoken_typing_without_enabling_key() {
        let tmp = tempfile::tempdir().unwrap();
        let (_d, desk, vault) = desk_with_vault(tmp.path(), false);

        assert!(!desk.typing_ready());
        assert_eq!(desk.view().typing, DictationTyping::Unknown);
        assert!(!desk.view().on);
        assert_eq!(desk.view().state, DictationKeyState::Off);

        desk.ask_typing_with(|restore| async move {
            assert!(restore.is_none());
            Ok(Some("synthetic-restore-token".into()))
        })
        .await;

        let view = desk.view();
        assert_eq!(view.typing, DictationTyping::Allowed);
        assert!(desk.typing_ready());
        assert!(vault.holds(TYPING_TOKEN, "synthetic-restore-token"));
        assert!(!view.on, "allowing typing must not enable F9");
        assert_eq!(view.state, DictationKeyState::Off);
        assert_eq!(view.key, None);
        assert_eq!(view.escape, DictationEscape::Unknown);
        assert_eq!(view.into, DictationInto::Cursor);

        // Once ready, asking again is a no-op and opens no second dialog.
        desk.ask_typing_with(|_| async {
            panic!("portal must not be called when typing is already ready")
        })
        .await;
        // A token saved before is ready on a fresh desk, the key still off.
        let tmp = tempfile::tempdir().unwrap();
        let (_d, desk, vault) = desk_with_vault(tmp.path(), false);
        vault.set(TYPING_TOKEN, "persisted-restore-token").unwrap();
        let view = desk.view();
        assert!(!view.on);
        assert_eq!(view.state, DictationKeyState::Off);
        assert_eq!(view.typing, DictationTyping::Allowed);
        assert!(desk.typing_ready());

        // Where the words go stays separate from the permission to type them.
        let tmp = tempfile::tempdir().unwrap();
        let (_d, desk, _vault) = desk_with_vault(tmp.path(), false);
        let v = desk
            .set(DictationKeyBody {
                into: Some(DictationInto::Ghost),
                ..DictationKeyBody::default()
            })
            .await;
        assert_eq!(v.into, DictationInto::Ghost);
        assert_eq!(v.typing, DictationTyping::Unknown);
        assert!(!v.on);

        let v = desk
            .set(DictationKeyBody {
                into: Some(DictationInto::Cursor),
                ..DictationKeyBody::default()
            })
            .await;
        assert_eq!(v.into, DictationInto::Cursor);
        assert_eq!(v.typing, DictationTyping::Unknown);
        assert!(!v.on);
    }

    #[tokio::test]
    async fn typing_refusal_retry_and_unavailable_states_preserve_key_and_escape() {
        let tmp = tempfile::tempdir().unwrap();
        let (_d, desk, vault) = desk_with_vault(tmp.path(), false);
        // Simulate a stale token that GNOME later refused.
        vault.set(TYPING_TOKEN, "stale-token").unwrap();
        lock(&desk.status).typing = DictationTyping::Refused;
        assert_eq!(desk.view().typing, DictationTyping::Refused);
        assert!(!desk.typing_ready());

        // A transient failure during retry must not clear refusal over a stale token.
        desk.ask_typing_with(|restore| async move {
            assert!(restore.is_none(), "refused retry asks fresh");
            Err(PortalError::Failed("no answer"))
        })
        .await;
        assert_eq!(desk.view().typing, DictationTyping::Refused);
        assert!(!desk.typing_ready());

        // An explicit refusal keeps Refused.
        desk.ask_typing_with(|_| async { Err(PortalError::Refused) })
            .await;
        assert_eq!(desk.view().typing, DictationTyping::Refused);
        assert!(!desk.typing_ready());

        // Retrying and accepting replaces the token and marks typing ready without enabling F9.
        desk.ask_typing_with(|restore| async move {
            assert!(restore.is_none());
            Ok(Some("fresh-restore-token".into()))
        })
        .await;
        let view = desk.view();
        assert_eq!(view.typing, DictationTyping::Allowed);
        assert!(desk.typing_ready());
        assert!(vault.holds(TYPING_TOKEN, "fresh-restore-token"));
        assert!(!view.on);
        assert_eq!(view.escape, DictationEscape::Unknown);

        // Unsupported desktop reports Unavailable without enabling F9.
        let tmp2 = tempfile::tempdir().unwrap();
        let (_d2, desk2, _vault2) = desk_with_vault(tmp2.path(), false);
        desk2
            .ask_typing_with(|_| async { Err(PortalError::Unavailable) })
            .await;
        assert_eq!(desk2.view().typing, DictationTyping::Unavailable);
        assert!(!desk2.typing_ready());
        assert!(!desk2.view().on);
        // A grant with no token to save, or a vault that is locked, is not ready either.

        let tmp = tempfile::tempdir().unwrap();
        let (_d, desk, _vault) = desk_with_vault(tmp.path(), false);
        desk.ask_typing_with(|_| async { Ok(None) }).await;
        assert_eq!(desk.view().typing, DictationTyping::Unknown);
        assert!(!desk.typing_ready());

        let tmp_locked = tempfile::tempdir().unwrap();
        let (_d2, desk_locked, _vault_locked) = desk_with_vault(tmp_locked.path(), true);
        desk_locked
            .ask_typing_with(|_| async { Ok(Some("unsavable-token".into())) })
            .await;
        assert_eq!(desk_locked.view().typing, DictationTyping::Unknown);
        assert!(!desk_locked.typing_ready());
    }
}
