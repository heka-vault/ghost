//! Local control API for the single linked T3 Code thread (ADR 0081, M5 tray selection).
//!
//! Four operator-only routes on the Unix socket:
//! - `GET /thread-link`: stored destination and live verification state (safe readable title
//!   when verified; never clears a broken link; never reads messages).
//! - `POST /thread-link/choices`: selectable threads for an explicit project ID or absolute
//!   workspace path (never guesses from cwd; never auto-selects).
//! - `PUT /thread-link`: save an operator-chosen destination (`project_id` + `thread_id`)
//!   only after live verification via `T3Transport::link_thread`.
//! - `DELETE /thread-link`: clear the persisted link explicitly.
//!
//! Privacy and access boundaries:
//! - Local control API only: no phone listener, outside listener, or model tool reaches these
//!   routes.
//! - No messages are sent or returned for UI.
//! - Thread titles are untrusted display text: sanitized to bounded single-line text, never
//!   written to disk, and omitted from `Debug` / tracing output.

use std::fmt;
use std::path::{Path, PathBuf};

use axum::Json;
use axum::extract::State;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::deps::SharedDeps;
use crate::error::{ApiError, ApiResult, Body, HTTPValidationError};

/// Default environment identifier for the local T3 Code server.
pub const LOCAL_ENVIRONMENT_ID: &str = "local";

/// Maximum accepted byte length for an opaque T3 identifier (`environment_id`, `project_id`,
/// `thread_id`).
pub const MAX_IDENTIFIER_LEN: usize = 256;

/// Maximum accepted byte length for an explicit project path.
pub const MAX_PROJECT_PATH_LEN: usize = 4096;

/// Maximum Unicode scalar values kept in a sanitized display title.
pub const MAX_TITLE_CHARS: usize = 120;

/// Maximum byte length for a timestamp string echoed from T3 metadata.
pub const MAX_TIMESTAMP_CHARS: usize = 64;

/// Verification state of the stored T3 Code thread link.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ThreadLinkState {
    /// No thread is currently linked.
    Unlinked,
    /// Stored link verified against T3 Code and ready to accept commands.
    Ready,
    /// Stored link exists in T3 Code, but the thread is read-only.
    ReadOnly,
    /// Stored link exists in T3 Code, but the thread is archived.
    Archived,
    /// Stored link failed verification (missing thread, project mismatch, environment
    /// mismatch, or corrupt link file). Never cleared automatically.
    Broken,
    /// Stored link exists on disk, but T3 Code could not be reached to verify it right now.
    /// Never cleared automatically.
    Unreachable,
}

/// Persisted destination identifiers of the linked T3 Code thread.
///
/// Mirrors `t3-link.json`: opaque identifiers and timestamp only, never titles or messages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ThreadLinkTarget {
    /// Target T3 Code environment identifier (e.g. `"local"`).
    pub environment_id: String,
    /// Stable T3 project identifier (`projectId`).
    pub project_id: String,
    /// Stable T3 thread identifier (`threadId`).
    pub thread_id: String,
    /// UTC timestamp recording when the operator explicitly linked this thread.
    pub linked_at: DateTime<Utc>,
}

/// The currently stored T3 Code thread link and its live verification state.
///
/// Custom `Debug` omits `title` so thread titles never leak into logs.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ThreadLinkView {
    pub state: ThreadLinkState,
    /// True when the stored link was verified against T3 Code on this call.
    pub verified: bool,
    /// Stored destination identifiers, or null when unlinked (or when the link file cannot be
    /// parsed).
    #[schema(required)]
    pub link: Option<ThreadLinkTarget>,
    /// Safe single-line display title resolved live from T3 Code when verified; never stored
    /// on disk or logged.
    #[schema(required)]
    pub title: Option<String>,
    /// Plain-language explanation when the link is read-only, archived, broken, or
    /// unreachable.
    #[schema(required)]
    pub problem: Option<String>,
}

impl fmt::Debug for ThreadLinkView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ThreadLinkView")
            .field("state", &self.state)
            .field("verified", &self.verified)
            .field("link", &self.link)
            .field("title_present", &self.title.is_some())
            .field("problem", &self.problem)
            .finish()
    }
}

impl ThreadLinkView {
    /// View when no T3 Code thread is linked.
    pub fn unlinked() -> Self {
        Self {
            state: ThreadLinkState::Unlinked,
            verified: false,
            link: None,
            title: None,
            problem: None,
        }
    }

    fn sanitized(mut self) -> Self {
        self.title = self.title.as_deref().and_then(sanitize_title);
        self
    }
}

/// Explicit project selector for `POST /thread-link/choices`.
///
/// Supply exactly one of `project_id` or `project_path`. Ghost never guesses a project from
/// its working directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ThreadLinkChoicesRequest {
    /// Canonical T3 project identifier (`projectId`).
    #[serde(default)]
    pub project_id: Option<String>,
    /// Explicit absolute filesystem path to a T3 project workspace.
    #[serde(default)]
    pub project_path: Option<String>,
}

/// Validated explicit project selector handed from the API layer to `Controller`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThreadLinkProjectSelector {
    Id(String),
    Path(PathBuf),
}

impl ThreadLinkChoicesRequest {
    /// Validates that exactly one explicit selector is provided and well-formed.
    pub fn into_selector(self) -> ApiResult<ThreadLinkProjectSelector> {
        match (self.project_id, self.project_path) {
            (Some(id), None) => {
                validate_identifier("project_id", &id)?;
                Ok(ThreadLinkProjectSelector::Id(id))
            }
            (None, Some(path)) => {
                let path = validate_project_path(&path)?;
                Ok(ThreadLinkProjectSelector::Path(path))
            }
            (None, None) => Err(ApiError::invalid(
                &["body"],
                "provide either project_id or project_path",
                "value_error",
            )),
            (Some(_), Some(_)) => Err(ApiError::invalid(
                &["body"],
                "provide only one of project_id or project_path",
                "value_error",
            )),
        }
    }
}

/// One selectable T3 Code thread returned by `POST /thread-link/choices`.
///
/// Custom `Debug` omits `title` so thread titles never leak into logs.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ThreadChoiceView {
    pub environment_id: String,
    pub project_id: String,
    pub thread_id: String,
    /// Safe single-line display title; never persisted or logged.
    #[schema(required)]
    pub title: Option<String>,
    /// Lifecycle status reported by T3 Code (e.g. `idle`, `running`, `waiting`, `completed`).
    pub status: String,
    /// Read-only threads cannot be linked as the command destination.
    pub read_only: bool,
    /// True if this choice matches Ghost's currently stored link.
    pub linked: bool,
    /// Last update timestamp reported by T3 Code, when present.
    #[schema(required)]
    pub updated_at: Option<String>,
}

impl fmt::Debug for ThreadChoiceView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ThreadChoiceView")
            .field("environment_id", &self.environment_id)
            .field("project_id", &self.project_id)
            .field("thread_id", &self.thread_id)
            .field("title_present", &self.title.is_some())
            .field("status", &self.status)
            .field("read_only", &self.read_only)
            .field("linked", &self.linked)
            .field("updated_at", &self.updated_at)
            .finish()
    }
}

/// Candidate T3 Code threads for an explicit project, in T3's order (newest first).
///
/// Ghost never auto-selects a thread from this list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ThreadLinkChoicesView {
    /// T3 environment queried (e.g. `"local"`).
    pub environment_id: String,
    /// Canonical T3 `projectId` observed from the returned threads (or the requested
    /// `project_id`), or null when a `project_path` has zero threads.
    #[schema(required)]
    pub project_id: Option<String>,
    /// Non-subagent threads returned by T3 Code.
    pub choices: Vec<ThreadChoiceView>,
}

impl ThreadLinkChoicesView {
    fn sanitized(mut self) -> Self {
        for choice in &mut self.choices {
            choice.title = choice.title.as_deref().and_then(sanitize_title);
            choice.updated_at = choice.updated_at.as_deref().and_then(sanitize_timestamp);
        }
        self
    }
}

/// Explicit operator selection for `PUT /thread-link`.
///
/// Both `project_id` and `thread_id` are required and verified against T3 Code before saving.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ThreadLinkSelectRequest {
    /// Target T3 Code environment identifier (defaults to `"local"` when omitted).
    #[serde(default)]
    pub environment_id: Option<String>,
    /// Stable T3 project identifier (`projectId`).
    pub project_id: String,
    /// Stable T3 thread identifier (`threadId`).
    pub thread_id: String,
}

impl ThreadLinkSelectRequest {
    /// Validates identifier syntax before handing the selection to `Controller`.
    pub fn validate(&self) -> ApiResult<()> {
        if let Some(env) = &self.environment_id {
            validate_identifier("environment_id", env)?;
        }
        validate_identifier("project_id", &self.project_id)?;
        validate_identifier("thread_id", &self.thread_id)?;
        Ok(())
    }
}

/// Result of `DELETE /thread-link`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ThreadLinkUnlinkView {
    /// True if a stored link existed and was removed; false if already unlinked.
    pub removed: bool,
}

/// Validates an opaque T3 identifier (`environment_id`, `project_id`, `thread_id`).
pub fn validate_identifier(field: &str, value: &str) -> ApiResult<()> {
    if value.is_empty() {
        return Err(ApiError::invalid(
            &["body", field],
            "must not be empty",
            "value_error",
        ));
    }
    if value.len() > MAX_IDENTIFIER_LEN {
        return Err(ApiError::invalid(
            &["body", field],
            "exceeds maximum length",
            "value_error",
        ));
    }
    if value.starts_with('-') {
        return Err(ApiError::invalid(
            &["body", field],
            "must not start with '-'",
            "value_error",
        ));
    }
    if value
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || c == '/' || c == '\\')
    {
        return Err(ApiError::invalid(
            &["body", field],
            "contains forbidden characters",
            "value_error",
        ));
    }
    Ok(())
}

/// Validates an explicit absolute project path without ever consulting Ghost's working
/// directory.
pub fn validate_project_path(value: &str) -> ApiResult<PathBuf> {
    if value.trim().is_empty() {
        return Err(ApiError::invalid(
            &["body", "project_path"],
            "must not be empty",
            "value_error",
        ));
    }
    if value.len() > MAX_PROJECT_PATH_LEN {
        return Err(ApiError::invalid(
            &["body", "project_path"],
            "exceeds maximum length",
            "value_error",
        ));
    }
    if value.starts_with('-') || value.chars().any(char::is_control) {
        return Err(ApiError::invalid(
            &["body", "project_path"],
            "contains forbidden characters",
            "value_error",
        ));
    }
    let path = Path::new(value);
    if !path.is_absolute() {
        return Err(ApiError::invalid(
            &["body", "project_path"],
            "must be an absolute path",
            "value_error",
        ));
    }
    Ok(path.to_path_buf())
}

/// Sanitizes an untrusted T3 thread title into a safe, bounded single-line display string.
///
/// Strips ANSI escape sequences, control characters, and Unicode bidi overrides; collapses
/// whitespace; caps length to [`MAX_TITLE_CHARS`]. Returns `None` if nothing readable remains.
pub fn sanitize_title(raw: &str) -> Option<String> {
    let mut cleaned = String::with_capacity(raw.len().min(MAX_TITLE_CHARS * 4));
    let mut chars = raw.chars().peekable();
    let mut prev_space = true;

    while let Some(c) = chars.next() {
        if c == '\x1b' {
            match chars.peek().copied() {
                // CSI sequence: ESC [ ... final byte in 0x40..=0x7E
                Some('[') => {
                    chars.next();
                    for b in chars.by_ref() {
                        if ('@'..='~').contains(&b) {
                            break;
                        }
                    }
                }
                // OSC sequence: ESC ] ... BEL or ST (ESC \)
                Some(']') => {
                    chars.next();
                    while let Some(b) = chars.next() {
                        if b == '\x07' {
                            break;
                        }
                        if b == '\x1b' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                Some(_) => {
                    chars.next();
                }
                None => {}
            }
            continue;
        }

        if is_bidi_or_format(c) {
            continue;
        }

        if c.is_whitespace() {
            if !prev_space {
                cleaned.push(' ');
                prev_space = true;
            }
            continue;
        }

        if c.is_control() {
            continue;
        }

        cleaned.push(c);
        prev_space = false;
    }

    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return None;
    }

    let count = trimmed.chars().count();
    if count <= MAX_TITLE_CHARS {
        return Some(trimmed.to_string());
    }

    let prefix: String = trimmed.chars().take(MAX_TITLE_CHARS - 1).collect();
    let prefix = prefix.trim_end();
    if prefix.is_empty() {
        return None;
    }
    Some(format!("{prefix}\u{2026}"))
}

fn is_bidi_or_format(c: char) -> bool {
    matches!(
        c,
        '\u{061C}'
            | '\u{200E}'
            | '\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}'
            | '\u{FEFF}'
    )
}

/// Sanitizes an optional metadata timestamp string from T3 Code.
pub fn sanitize_timestamp(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > MAX_TIMESTAMP_CHARS
        || trimmed.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return None;
    }
    Some(trimmed.to_string())
}

// --- routes ------------------------------------------------------------------------------

/// The stored T3 Code destination and its live verification state.
#[utoipa::path(get, path = "/thread-link", operation_id = "get_thread_link_thread_link_get",
    tag = "thread-link", summary = "Get linked T3 thread",
    description = "Return the stored T3 Code destination and verify it against T3 without reading messages. Includes a sanitized display title when verified. Never auto-selects or clears a broken link.",
    responses((status = 200, description = "Successful Response", body = ThreadLinkView),
              (status = 503, description = "Thread linking is not available")))]
async fn get_thread_link(State(deps): State<SharedDeps>) -> ApiResult<Json<ThreadLinkView>> {
    deps.control
        .thread_link()
        .await
        .map(ThreadLinkView::sanitized)
        .map(Json)
}

/// Candidate T3 Code threads for an explicit project ID or absolute workspace path.
#[utoipa::path(post, path = "/thread-link/choices",
    operation_id = "list_thread_link_choices_thread_link_choices_post",
    tag = "thread-link", summary = "List linkable T3 threads",
    description = "List non-subagent threads for an explicit T3 project ID or absolute workspace path. Never guesses a project from cwd and never auto-selects a thread.",
    request_body = ThreadLinkChoicesRequest,
    responses((status = 200, description = "Successful Response", body = ThreadLinkChoicesView),
              (status = 404, description = "T3 project not found"),
              (status = 422, description = "Validation Error", body = HTTPValidationError),
              (status = 503, description = "T3 Code is unavailable")))]
async fn list_thread_link_choices(
    State(deps): State<SharedDeps>,
    Body(req): Body<ThreadLinkChoicesRequest>,
) -> ApiResult<Json<ThreadLinkChoicesView>> {
    let selector = req.into_selector()?;
    deps.control
        .thread_link_choices(selector)
        .await
        .map(ThreadLinkChoicesView::sanitized)
        .map(Json)
}

/// Verify and save an operator-chosen T3 Code thread link.
#[utoipa::path(put, path = "/thread-link", operation_id = "set_thread_link_thread_link_put",
    tag = "thread-link", summary = "Set linked T3 thread",
    description = "Verify that the chosen thread exists in the chosen project and is writable, then persist its opaque identifiers only (never titles or messages).",
    request_body = ThreadLinkSelectRequest,
    responses((status = 200, description = "Successful Response", body = ThreadLinkView),
              (status = 404, description = "T3 thread not found"),
              (status = 409, description = "Thread belongs to another project, is read-only, or is archived"),
              (status = 422, description = "Validation Error", body = HTTPValidationError),
              (status = 503, description = "T3 Code is unavailable")))]
async fn set_thread_link(
    State(deps): State<SharedDeps>,
    Body(req): Body<ThreadLinkSelectRequest>,
) -> ApiResult<Json<ThreadLinkView>> {
    req.validate()?;
    deps.control
        .set_thread_link(req)
        .await
        .map(ThreadLinkView::sanitized)
        .map(Json)
}

/// Explicitly clear the stored T3 Code thread link.
#[utoipa::path(delete, path = "/thread-link", operation_id = "clear_thread_link_thread_link_delete",
    tag = "thread-link", summary = "Unlink T3 thread",
    description = "Explicitly clear Ghost's stored T3 Code thread link.",
    responses((status = 200, description = "Successful Response", body = ThreadLinkUnlinkView),
              (status = 409, description = "Refused to remove an invalid link path"),
              (status = 503, description = "Thread linking is not available")))]
async fn clear_thread_link(
    State(deps): State<SharedDeps>,
) -> ApiResult<Json<ThreadLinkUnlinkView>> {
    deps.control.clear_thread_link().await.map(Json)
}

pub fn router() -> OpenApiRouter<SharedDeps> {
    OpenApiRouter::new()
        .routes(routes!(get_thread_link, set_thread_link, clear_thread_link))
        .routes(routes!(list_thread_link_choices))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_title_strips_controls_ansi_and_bidi_and_bounds_length() {
        assert_eq!(sanitize_title("   \n\t  "), None);
        assert_eq!(
            sanitize_title("\x1b[31mFix\x1b[0m\t\n  tray\u{202E}link\x07 "),
            Some("Fix traylink".to_string())
        );
        let long = "a".repeat(200);
        let bounded = sanitize_title(&long).unwrap();
        assert_eq!(bounded.chars().count(), MAX_TITLE_CHARS);
        assert!(bounded.ends_with('\u{2026}'));
        // Idempotent
        assert_eq!(sanitize_title(&bounded), Some(bounded));
    }

    #[test]
    fn debug_formats_never_expose_thread_titles() {
        let secret_title = "SUPER-PRIVATE-THREAD-TITLE-9911";
        let view = ThreadLinkView {
            state: ThreadLinkState::Ready,
            verified: true,
            link: Some(ThreadLinkTarget {
                environment_id: "local".into(),
                project_id: "proj-1".into(),
                thread_id: "thr-1".into(),
                linked_at: Utc::now(),
            }),
            title: Some(secret_title.into()),
            problem: None,
        };
        let choice = ThreadChoiceView {
            environment_id: "local".into(),
            project_id: "proj-1".into(),
            thread_id: "thr-1".into(),
            title: Some(secret_title.into()),
            status: "idle".into(),
            read_only: false,
            linked: true,
            updated_at: Some("2026-12-14T20:00:00Z".into()),
        };
        assert!(!format!("{view:?}").contains(secret_title));
        assert!(!format!("{choice:?}").contains(secret_title));
    }
}
