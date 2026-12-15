//! Domain types, wire schemas, validation, and deterministic matching for the T3 thread transport.
//!
//! All JSON wire representations match the installed `t3` CLI (`t3 thread list --json`,
//! `t3 thread show --json`, `t3 thread send [--wait] --json`, `t3 environment list --json`)
//! verified against the bundled CLI implementation (`apps/server/dist/binCli-*.mjs` and
//! `src-*.mjs`).
//!
//! # Privacy boundary
//!
//! - [`ThreadLink`] persists **only** opaque identifiers (`environment_id`, `project_id`,
//!   `thread_id`) and a timestamp — never thread titles, messages, replies, questions, or
//!   auth credentials.
//! - [`T3Error`] never embeds user speech, message text, or answer text.

use std::fmt;
use std::path::PathBuf;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Canonical environment identifier representing the local T3 Code server.
pub const LOCAL_ENVIRONMENT_ID: &str = "local";

/// Maximum accepted byte length for an opaque T3 identifier (`environment_id`, `project_id`,
/// `thread_id`, `request_id`, `run_id`).
pub const MAX_IDENTIFIER_LEN: usize = 256;

/// Validates an opaque T3 identifier before persistence or use as a CLI argument.
///
/// Rejects empty values, leading/trailing or embedded whitespace, ASCII control characters,
/// leading `-` (prevents CLI flag injection when passed as a positional argument), and
/// overlong strings.
pub fn validate_identifier(kind: &'static str, value: &str) -> Result<(), T3Error> {
    if value.is_empty() {
        return Err(T3Error::InvalidIdentifier {
            kind,
            reason: "must not be empty",
        });
    }
    if value.len() > MAX_IDENTIFIER_LEN {
        return Err(T3Error::InvalidIdentifier {
            kind,
            reason: "exceeds maximum length",
        });
    }
    if value.starts_with('-') {
        return Err(T3Error::InvalidIdentifier {
            kind,
            reason: "must not start with '-'",
        });
    }
    if value
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || c == '/' || c == '\\')
    {
        return Err(T3Error::InvalidIdentifier {
            kind,
            reason: "contains forbidden characters",
        });
    }
    Ok(())
}

/// Persistent link to the single explicitly chosen T3 Code destination thread.
///
/// Contains only stable identifiers (no thread titles, prompts, or private message content).
/// Ghost never auto-selects or silently switches this link based on window focus or recency.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadLink {
    /// Target T3 Code environment identifier (defaults to [`LOCAL_ENVIRONMENT_ID`]).
    pub environment_id: String,
    /// Stable T3 project identifier (`projectId`).
    pub project_id: String,
    /// Stable T3 thread identifier (`threadId`).
    pub thread_id: String,
    /// UTC timestamp recording when the operator explicitly linked this thread.
    pub linked_at: DateTime<Utc>,
}

impl ThreadLink {
    /// Creates a new link targeting the local T3 Code environment with the current UTC time.
    pub fn local(
        project_id: impl Into<String>,
        thread_id: impl Into<String>,
    ) -> Result<Self, T3Error> {
        Self::new(LOCAL_ENVIRONMENT_ID, project_id, thread_id)
    }

    /// Creates a validated link for an explicit environment, project, and thread.
    pub fn new(
        environment_id: impl Into<String>,
        project_id: impl Into<String>,
        thread_id: impl Into<String>,
    ) -> Result<Self, T3Error> {
        let link = Self {
            environment_id: environment_id.into(),
            project_id: project_id.into(),
            thread_id: thread_id.into(),
            linked_at: Utc::now(),
        };
        link.validate()?;
        Ok(link)
    }

    /// Validates all three stable identifiers.
    pub fn validate(&self) -> Result<(), T3Error> {
        validate_identifier("environment_id", &self.environment_id)?;
        validate_identifier("project_id", &self.project_id)?;
        validate_identifier("thread_id", &self.thread_id)?;
        Ok(())
    }

    /// Returns true if `other` refers to the exact same environment, project, and thread.
    pub fn same_target(&self, other: &Self) -> bool {
        self.environment_id == other.environment_id
            && self.project_id == other.project_id
            && self.thread_id == other.thread_id
    }
}

/// Explicit selector for which T3 project's threads to list.
///
/// Never implicitly defaults to the process's current working directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectSelector {
    /// Canonical T3 project ID (`projectId`).
    Id(String),
    /// Explicit filesystem path inside a T3 project workspace.
    Path(PathBuf),
}

impl ProjectSelector {
    /// Validates the selector and converts it into the argument for `--project`.
    pub(crate) fn to_cli_arg(&self) -> Result<String, T3Error> {
        match self {
            Self::Id(id) => {
                validate_identifier("project_id", id)?;
                Ok(id.clone())
            }
            Self::Path(path) => {
                let s = path.to_str().ok_or(T3Error::InvalidProjectSelector {
                    reason: "project path must be valid UTF-8",
                })?;
                if s.trim().is_empty() {
                    return Err(T3Error::InvalidProjectSelector {
                        reason: "project path must not be empty",
                    });
                }
                if s.starts_with('-') || s.chars().any(|c| c.is_control()) {
                    return Err(T3Error::InvalidProjectSelector {
                        reason: "project path contains forbidden characters",
                    });
                }
                Ok(s.to_string())
            }
        }
    }
}

/// Linked T3 Code environment reported by `t3 environment list --json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentSummary {
    pub environment_id: String,
    pub label: String,
    pub status: String,
    #[serde(default)]
    pub access: String,
    #[serde(default)]
    pub urls: Vec<String>,
    #[serde(default)]
    pub last_error: Option<String>,
}

/// T3 Code project metadata (from `t3 project list --json` when supported by the CLI).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSummary {
    pub id: String,
    pub title: String,
    pub workspace_root: String,
}

/// Project and its threads discovered from an explicit workspace root via `t3 thread list`.
///
/// Used when the installed `t3` CLI does not expose a `t3 project list` subcommand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredProject {
    /// Workspace root passed to `t3 thread list --project <root>`.
    pub workspace_root: PathBuf,
    /// Canonical T3 `projectId` observed from the returned threads (`None` when the project
    /// exists in T3 but currently has zero non-subagent threads).
    pub project_id: Option<String>,
    /// Non-subagent threads in this project, in the order returned by T3 (newest first).
    pub threads: Vec<ThreadSummary>,
}

/// Lifecycle status of a T3 thread (`lL = "idle" | R6` in T3's schema).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadStatus {
    Idle,
    Preparing,
    Queued,
    Starting,
    Running,
    Waiting,
    Completed,
    Interrupted,
    Failed,
    Cancelled,
    RolledBack,
    #[serde(other)]
    Unknown,
}

impl ThreadStatus {
    /// Returns true if the thread is currently preparing, queued, starting, or running a turn.
    pub fn is_active(self) -> bool {
        matches!(
            self,
            Self::Preparing | Self::Queued | Self::Starting | Self::Running
        )
    }

    /// Returns true if the thread stopped in a non-completed error/abort state.
    pub fn is_terminal_failure(self) -> bool {
        matches!(
            self,
            Self::Failed | Self::Cancelled | Self::Interrupted | Self::RolledBack
        )
    }
}

/// Status of an individual T3 run (`R6` in T3's schema).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Preparing,
    Queued,
    Starting,
    Running,
    Waiting,
    Completed,
    Interrupted,
    Failed,
    Cancelled,
    RolledBack,
    #[serde(other)]
    Unknown,
}

impl RunStatus {
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Completed | Self::Failed | Self::Cancelled | Self::Interrupted | Self::RolledBack
        )
    }

    pub fn is_failure(self) -> bool {
        matches!(
            self,
            Self::Failed | Self::Cancelled | Self::Interrupted | Self::RolledBack
        )
    }
}

/// Confirmed delivery mode reported by `t3 thread send --json` (without `--wait`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryKind {
    Started,
    Queued,
    Steered,
    Restarted,
    Answered,
    #[serde(other)]
    Unknown,
}

/// Summary of a thread returned by `t3 thread list --project <...> --json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadSummary {
    pub thread_id: String,
    pub project_id: String,
    pub title: String,
    #[serde(default)]
    pub link: Option<String>,
    pub status: ThreadStatus,
    #[serde(default)]
    pub latest_run_id: Option<String>,
    #[serde(default)]
    pub provider_instance_id: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub waiting_for_input: bool,
    #[serde(default)]
    pub settled: bool,
    #[serde(default)]
    pub snoozed: bool,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub blocked_on_thread_wait: bool,
    #[serde(default)]
    pub parent_thread_id: Option<String>,
    #[serde(default)]
    pub relationship_to_parent: Option<String>,
    #[serde(default)]
    pub read_only: bool,
    #[serde(default)]
    pub item_count: u64,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

impl ThreadSummary {
    /// Builds a validated [`ThreadLink`] for this thread in `environment_id`.
    pub fn to_link(&self, environment_id: impl Into<String>) -> Result<ThreadLink, T3Error> {
        ThreadLink::new(
            environment_id,
            self.project_id.clone(),
            self.thread_id.clone(),
        )
    }
}

/// Detailed thread metadata returned under `.thread` in `t3 thread show --json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadDetail {
    pub thread_id: String,
    pub project_id: String,
    pub title: String,
    #[serde(default)]
    pub link: Option<String>,
    pub status: ThreadStatus,
    #[serde(default)]
    pub latest_run_id: Option<String>,
    #[serde(default)]
    pub active_run_id: Option<String>,
    #[serde(default)]
    pub provider_instance_id: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub worktree_path: Option<String>,
    #[serde(default)]
    pub parent_thread_id: Option<String>,
    #[serde(default)]
    pub relationship_to_parent: Option<String>,
    #[serde(default)]
    pub read_only: bool,
    #[serde(default)]
    pub run_count: u64,
    #[serde(default)]
    pub item_count: u64,
    #[serde(default)]
    pub pending_request_count: u64,
    #[serde(default)]
    pub pending_question_request_ids: Vec<String>,
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub settled: bool,
    #[serde(default)]
    pub snoozed: bool,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub blocked_on_thread_wait: bool,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
    /// Optional structured pending questions if provided by a newer `t3` CLI version.
    #[serde(default)]
    pub pending_questions: Option<Vec<WirePendingQuestion>>,
}

/// Role of a message returned by `t3 thread show --json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageRole {
    User,
    Assistant,
    System,
    #[serde(other)]
    Unknown,
}

/// A message returned under `.messages` in `t3 thread show --json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadMessage {
    pub role: MessageRole,
    #[serde(default)]
    pub run_id: Option<String>,
    pub text: String,
}

/// Forward-compatible choice representation for structured pending questions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuestionChoice {
    pub label: String,
    #[serde(default)]
    pub description: Option<String>,
}

/// Forward-compatible wire structure if a newer `t3` CLI emits full question details in JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WirePendingQuestion {
    #[serde(default)]
    pub request_id: Option<String>,
    #[serde(default)]
    pub question_id: Option<String>,
    #[serde(default)]
    pub prompt: Option<String>,
    #[serde(default)]
    pub choices: Vec<QuestionChoice>,
}

/// Exact correlation handle for a single pending question on a specific linked thread.
///
/// Pass this back to [`super::T3Transport::answer_pending_question`] so Ghost verifies the
/// thread, project, environment, and pending request identity before submitting an answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingQuestionRef {
    pub environment_id: String,
    pub project_id: String,
    pub thread_id: String,
    /// Exact `RuntimeRequestId` reported by T3 (`pendingQuestionRequestIds`), when available.
    pub request_id: Option<String>,
    /// Active or latest run ID observed when the question was discovered.
    pub run_id: Option<String>,
}

/// Details of a single pending question waiting on the linked thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingQuestion {
    /// Correlation reference required to answer this exact question safely.
    pub reference: PendingQuestionRef,
    /// Structured question prompt when exposed by the CLI (currently `None` on the installed
    /// `t3` CLI, which omits `t3_pending_request` read payloads from `t3 thread show --json`).
    pub prompt: Option<String>,
    /// Structured answer choices when exposed by the CLI (empty when not exposed).
    pub choices: Vec<QuestionChoice>,
    /// Latest assistant message text from `t3 thread show`, provided as fallback context when
    /// structured question text is unavailable from the CLI.
    pub latest_assistant_context: Option<String>,
}

/// Derived state of pending questions on an inspected thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PendingQuestionState {
    /// No pending question is waiting on the thread.
    None,
    /// Exactly one pending question is waiting and can be correlated and answered.
    Single(PendingQuestion),
    /// More than one pending request/question is waiting; `t3 thread send` refuses these and
    /// the operator must answer them in T3 Code.
    Multiple {
        count: u64,
        request_ids: Vec<String>,
    },
}

impl PendingQuestionState {
    pub fn is_pending(&self) -> bool {
        !matches!(self, Self::None)
    }

    pub fn as_single(&self) -> Option<&PendingQuestion> {
        match self {
            Self::Single(q) => Some(q),
            _ => None,
        }
    }
}

/// Full inspected state of a T3 thread from `t3 thread show --json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadSnapshot {
    pub thread: ThreadDetail,
    pub messages: Vec<ThreadMessage>,
    pub error: Option<String>,
    pub pending_question: PendingQuestionState,
}

impl ThreadSnapshot {
    /// Captures a lightweight cursor of thread progress for post-failure delivery reconciliation.
    pub fn cursor(&self) -> ThreadCursor {
        ThreadCursor {
            thread_id: self.thread.thread_id.clone(),
            project_id: self.thread.project_id.clone(),
            run_count: self.thread.run_count,
            item_count: self.thread.item_count,
            latest_run_id: self.thread.latest_run_id.clone(),
            active_run_id: self.thread.active_run_id.clone(),
            status: self.thread.status,
            updated_at: self.thread.updated_at.clone(),
        }
    }

    /// Returns the most recent assistant message text, if any.
    pub fn latest_assistant_message(&self) -> Option<&ThreadMessage> {
        self.messages
            .iter()
            .rev()
            .find(|m| m.role == MessageRole::Assistant)
    }
}

/// Health classification of a persisted [`ThreadLink`] checked against the live T3 server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkHealth {
    /// Thread exists, matches the stored project ID, and can receive messages.
    Ready,
    /// Thread exists and matches, but is marked `readOnly` (e.g., provider-managed subagent).
    ReadOnly,
    /// Thread exists and matches, but is archived.
    Archived,
}

/// Result of inspecting the currently linked thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkedThreadInspection {
    pub link: ThreadLink,
    pub health: LinkHealth,
    pub snapshot: ThreadSnapshot,
}

/// Snapshot of monotonic/identifying thread counters captured right before a send/answer call.
///
/// Used by [`super::T3Transport::reconcile`] when delivery is uncertain so Ghost can check
/// whether the thread state advanced before offering another send.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadCursor {
    pub thread_id: String,
    pub project_id: String,
    pub run_count: u64,
    pub item_count: u64,
    pub latest_run_id: Option<String>,
    pub active_run_id: Option<String>,
    pub status: ThreadStatus,
    pub updated_at: String,
}

/// Controls whether sending an instruction waits for completion or returns after enqueue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendMode {
    /// Runs `t3 thread send <thread> - --wait --json` and returns the completed reply or
    /// pending question (exit code 2).
    Wait,
    /// Runs `t3 thread send <thread> - --json` without `--wait` and returns a confirmed
    /// [`DispatchReceipt`] (`started`, `queued`, `steered`, or `restarted`).
    ///
    /// Use this mode when the caller needs confirmed `DeliveryKind::Queued` before saying
    /// "queued".
    Enqueue,
}

/// Confirmed dispatch receipt from `t3 thread send <thread> - --json` (without `--wait`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DispatchReceipt {
    pub thread_id: String,
    pub project_id: String,
    pub message_id: String,
    pub run_id: String,
    pub status: RunStatus,
    pub delivery: DeliveryKind,
}

impl DispatchReceipt {
    /// Returns true only when T3 explicitly confirmed `delivery == "queued"`.
    pub fn is_confirmed_queued(&self) -> bool {
        self.delivery == DeliveryKind::Queued
    }
}

/// Completed agent reply from `t3 thread send <thread> - --wait --json`.
#[derive(Debug, Clone, PartialEq)]
pub struct ThreadReply {
    pub thread_id: String,
    pub project_id: String,
    pub run_id: Option<String>,
    pub text: Option<String>,
    pub structured_output: Option<serde_json::Value>,
}

/// Result of sending a new instruction to the linked thread.
#[derive(Debug, Clone, PartialEq)]
pub enum SendOutcome {
    /// The instruction was dispatched (`SendMode::Enqueue`) with confirmed delivery status.
    Dispatched(DispatchReceipt),
    /// The run finished (`SendMode::Wait`) with a reply.
    Replied(ThreadReply),
    /// The run paused waiting for an operator answer (CLI exit code 2 / `status == "waiting"`).
    PendingQuestion {
        thread_id: String,
        project_id: String,
        run_id: Option<String>,
        pending: PendingQuestionState,
    },
}

/// Controls how [`super::T3Transport::answer_pending_question`] invokes `t3 thread send`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnswerMode {
    /// Runs `t3 thread send <thread> - --json` (no `--wait`).
    ///
    /// **Strongest race protection**: T3 explicitly returns `{ delivery: "answered", requestId }`
    /// or `{ delivery: "started" | "queued", ... }`, letting Ghost verify the exact `requestId`
    /// answered and detect even a sub-millisecond TOCTOU race where the question was answered
    /// elsewhere between pre-check and send. Follow with [`super::T3Transport::wait_for_run`]
    /// if you also want the resumed run's final reply.
    Submit,
    /// Runs `t3 thread send <thread> - --wait --json` after verifying the exact question is
    /// still pending. Returns the resumed run's reply or next pending question directly.
    SubmitAndWait,
}

/// Confirmed receipt that a specific pending question was answered (`AnswerMode::Submit`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnswerReceipt {
    pub thread_id: String,
    pub project_id: String,
    pub request_id: String,
}

/// Result of answering a still-pending question on the linked thread.
#[derive(Debug, Clone, PartialEq)]
pub enum AnswerOutcome {
    /// The exact pending question was answered (`AnswerMode::Submit`).
    Answered(AnswerReceipt),
    /// The answer was submitted and the resumed run completed (`AnswerMode::SubmitAndWait`).
    Replied(ThreadReply),
    /// The answer was submitted and the resumed run paused on another pending question.
    PendingQuestion {
        thread_id: String,
        project_id: String,
        run_id: Option<String>,
        pending: PendingQuestionState,
    },
}

/// Which mutating operation encountered uncertain delivery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UncertainOperation {
    SendInstruction,
    AnswerQuestion { expected_request_id: Option<String> },
}

/// Why delivery could not be confirmed (no blind retry is performed).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UncertaintyReason {
    /// The CLI subprocess exceeded its configured timeout.
    Timeout,
    /// The T3 server became unreachable mid-operation (could have occurred after acceptance).
    ServerUnreachable,
    /// The CLI subprocess exited with an unexpected status or signal without a definite
    /// pre-delivery refusal.
    UnexpectedExit { code: Option<i32> },
    /// The CLI subprocess stdout could not be parsed as the expected JSON schema.
    MalformedResponse,
    /// The CLI subprocess stdout/stderr exceeded the configured capture limit.
    OutputLimitExceeded,
    /// A new pending question appeared in the race window between pre-check and send, so
    /// `t3 thread send` unexpectedly answered that request instead of starting a turn.
    RacedIntoQuestionAnswer { request_id: String },
}

/// Context returned whenever a send or answer might have been accepted by T3 without a
/// confirmed response. Pass to [`super::T3Transport::reconcile`] before offering a retry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UncertainDelivery {
    pub operation: UncertainOperation,
    pub pre_send: ThreadCursor,
    pub reason: UncertaintyReason,
}

/// Result of reconciling an [`UncertainDelivery`] against fresh `t3 thread show` state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reconciliation {
    /// Thread counters/status did not advance compared to `pre_send`. Delivery has not been
    /// observed; the operator may choose whether to retry.
    NoStateChangeObserved { snapshot: ThreadSnapshot },
    /// The thread is now actively running or queued (run/item counters or active run advanced).
    ObservedInProgress { snapshot: ThreadSnapshot },
    /// The thread advanced and reached `completed` status.
    ObservedCompleted {
        snapshot: ThreadSnapshot,
        latest_reply: Option<String>,
    },
    /// The thread advanced and ended in a failure/cancelled/interrupted state.
    ObservedFailed {
        snapshot: ThreadSnapshot,
        error: Option<String>,
    },
    /// The thread is waiting on a pending question (either newly raised or replacing a prior one).
    ObservedPendingQuestion {
        snapshot: ThreadSnapshot,
        pending: PendingQuestionState,
    },
    /// Thread state changed in another way (e.g., item count or timestamp advanced while idle).
    ObservedStateChanged { snapshot: ThreadSnapshot },
    /// For an uncertain answer: the exact same pending question is still waiting on the thread.
    QuestionStillPending {
        snapshot: ThreadSnapshot,
        pending: PendingQuestion,
    },
    /// For an uncertain answer: the question is no longer pending (answered either by this call
    /// or elsewhere). Do not resend the answer.
    QuestionNoLongerPending { snapshot: ThreadSnapshot },
}

/// Result of explicitly polling a thread until a run settles ([`super::T3Transport::wait_for_run`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunWaitOutcome {
    Completed {
        snapshot: ThreadSnapshot,
        reply: Option<String>,
    },
    PendingQuestion {
        snapshot: ThreadSnapshot,
        pending: PendingQuestionState,
    },
    Failed {
        snapshot: ThreadSnapshot,
        status: ThreadStatus,
        error: Option<String>,
    },
    TimedOut {
        last_snapshot: ThreadSnapshot,
    },
}

/// Deterministic result of matching a spoken/typed thread query against a thread list.
///
/// Never automatically selects the newest/latest thread on an empty query or ambiguity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThreadMatchResult {
    /// No thread matched the query (or the query was empty).
    NoMatch,
    /// Exactly one thread unambiguously matched.
    Unique(Box<ThreadSummary>),
    /// Multiple threads matched; present choices (e.g., numbered) for explicit selection.
    Ambiguous(Vec<ThreadSummary>),
}

/// Deterministically matches a user query (such as `"documentation"` from *"switch to the
/// documentation thread"*) against candidate threads without ever falling back to newest.
///
/// Matching precedence:
/// 1. Exact thread ID match.
/// 2. Case-insensitive exact title match.
/// 3. Case-insensitive title prefix match.
/// 4. Case-insensitive all-query-words match against title words/substrings.
///
/// If more than one candidate matches at the winning precedence tier, returns
/// [`ThreadMatchResult::Ambiguous`] (capped to `max_choices`, preserving input order).
pub fn match_threads(
    candidates: &[ThreadSummary],
    query: &str,
    max_choices: usize,
) -> ThreadMatchResult {
    let trimmed = query.trim();
    if trimmed.is_empty() || candidates.is_empty() {
        return ThreadMatchResult::NoMatch;
    }

    // 1. Exact thread ID match.
    if let Some(exact_id) = candidates.iter().find(|t| t.thread_id == trimmed) {
        return ThreadMatchResult::Unique(Box::new(exact_id.clone()));
    }

    let q_lower = trimmed.to_lowercase();

    // 2. Exact title match (case-insensitive).
    let exact_title: Vec<ThreadSummary> = candidates
        .iter()
        .filter(|t| t.title.trim().to_lowercase() == q_lower)
        .cloned()
        .collect();
    if !exact_title.is_empty() {
        return finalize_matches(exact_title, max_choices);
    }

    // 3. Title prefix match (case-insensitive).
    let prefix_title: Vec<ThreadSummary> = candidates
        .iter()
        .filter(|t| t.title.trim().to_lowercase().starts_with(&q_lower))
        .cloned()
        .collect();
    if !prefix_title.is_empty() {
        return finalize_matches(prefix_title, max_choices);
    }

    // 4. All query tokens appear in the title (case-insensitive).
    let tokens: Vec<&str> = q_lower.split_whitespace().collect();
    let token_matches: Vec<ThreadSummary> = candidates
        .iter()
        .filter(|t| {
            let title_lower = t.title.to_lowercase();
            tokens.iter().all(|tok| title_lower.contains(tok))
        })
        .cloned()
        .collect();
    finalize_matches(token_matches, max_choices)
}

fn finalize_matches(mut matches: Vec<ThreadSummary>, max_choices: usize) -> ThreadMatchResult {
    match matches.len() {
        0 => ThreadMatchResult::NoMatch,
        1 => ThreadMatchResult::Unique(Box::new(matches.remove(0))),
        _ => {
            if max_choices > 0 && matches.len() > max_choices {
                matches.truncate(max_choices);
            }
            ThreadMatchResult::Ambiguous(matches)
        }
    }
}

/// Selects a thread from a previously presented choice list by 1-based spoken number
/// (`"1"` -> index 0). Returns `None` for 0 or out-of-range indices.
pub fn select_thread_by_number(
    choices: &[ThreadSummary],
    one_based_number: usize,
) -> Option<&ThreadSummary> {
    one_based_number
        .checked_sub(1)
        .and_then(|idx| choices.get(idx))
}

/// Typed errors for the T3 thread transport.
///
/// Separates definite pre-delivery errors (safe to keep the unsent instruction and prompt
/// the operator) from [`T3Error::UncertainDelivery`] (must reconcile before retrying) and
/// question-correlation rejections. Never embeds private message or answer text.
#[derive(Debug, Error)]
pub enum T3Error {
    #[error("invalid {kind}: {reason}")]
    InvalidIdentifier {
        kind: &'static str,
        reason: &'static str,
    },

    #[error("invalid project selector: {reason}")]
    InvalidProjectSelector { reason: &'static str },

    #[error("message text must not be empty")]
    EmptyMessage,

    #[error("no T3 thread is currently linked")]
    NoLinkedThread,

    #[error("persisted T3 link state is invalid: {reason}")]
    InvalidLinkState { reason: String },

    #[error("failed to access T3 link store: {0}")]
    LinkStoreIo(#[source] std::io::Error),

    #[error(
        "linked thread environment mismatch: transport targets '{expected}', link targets '{actual}'"
    )]
    EnvironmentMismatch { expected: String, actual: String },

    #[error(
        "linked thread '{thread_id}' belongs to project '{actual_project_id}', not linked project '{expected_project_id}'"
    )]
    LinkProjectMismatch {
        thread_id: String,
        expected_project_id: String,
        actual_project_id: String,
    },

    #[error("linked thread '{thread_id}' is read-only and cannot accept messages")]
    ThreadReadOnly { thread_id: String },

    #[error("linked thread '{thread_id}' is archived and cannot accept messages")]
    ThreadArchived { thread_id: String },

    #[error("linked thread changed or was cleared before delivery")]
    LinkChanged {
        expected_thread_id: Option<String>,
        current_thread_id: Option<String>,
    },

    #[error("cannot send a new instruction to thread '{thread_id}' while a question is pending")]
    PendingQuestionBlocksSend {
        thread_id: String,
        pending: Box<PendingQuestionState>,
    },

    #[error(
        "pending question targets a different thread/project/environment than the linked thread"
    )]
    QuestionThreadMismatch {
        expected_thread_id: String,
        actual_thread_id: String,
    },

    #[error("question on thread '{thread_id}' is no longer pending")]
    QuestionNoLongerPending {
        thread_id: String,
        expected_request_id: Option<String>,
    },

    #[error("pending question on thread '{thread_id}' changed before answering")]
    QuestionChanged {
        thread_id: String,
        expected_request_id: Option<String>,
        current_request_id: Option<String>,
    },

    #[error("cannot verify pending question identity on thread '{thread_id}'")]
    QuestionIdentityUnverifiable {
        thread_id: String,
        expected_request_id: String,
    },

    #[error("thread '{thread_id}' is waiting on {count} pending questions; answer them in T3 Code")]
    MultiplePendingQuestions {
        thread_id: String,
        count: u64,
        request_ids: Vec<String>,
    },

    #[error(
        "answer on thread '{thread_id}' raced with another answer and was sent as a new turn ({delivery:?})"
    )]
    AnswerRacedToNewTurn {
        thread_id: String,
        expected_request_id: Option<String>,
        run_id: String,
        message_id: String,
        delivery: DeliveryKind,
    },

    #[error(
        "answer on thread '{thread_id}' landed on a different pending request ('{actual_request_id}') than expected ('{expected_request_id}')"
    )]
    AnsweredDifferentRequest {
        thread_id: String,
        expected_request_id: String,
        actual_request_id: String,
    },

    #[error("t3 CLI binary not found")]
    CliNotFound,

    #[error("no running T3 Code server")]
    ServerNotRunning,

    #[error("T3 Code server is unreachable")]
    ServerUnreachable,

    #[error("T3 project not found")]
    ProjectNotFound,

    #[error("T3 thread '{thread_id}' not found")]
    ThreadNotFound { thread_id: String },

    #[error("installed t3 CLI does not support subcommand '{subcommand}'")]
    UnsupportedCliSubcommand { subcommand: &'static str },

    #[error("T3 server is missing a required tool for '{operation}'")]
    ServerToolMissing { operation: &'static str },

    #[error("t3 CLI timed out during '{operation}'")]
    CliTimeout { operation: &'static str },

    #[error("t3 CLI output exceeded {limit} bytes during '{operation}'")]
    CliOutputLimitExceeded {
        operation: &'static str,
        limit: usize,
    },

    #[error("t3 CLI failed during '{operation}' (exit {code:?})")]
    CliFailed {
        operation: &'static str,
        code: Option<i32>,
    },

    #[error("unexpected JSON response from t3 CLI during '{operation}'")]
    ProtocolError { operation: &'static str },

    #[error("T3 run on thread '{thread_id}' stopped with status {status:?}")]
    RunFailed {
        thread_id: String,
        run_id: Option<String>,
        status: RunStatus,
        error: Option<String>,
    },

    #[error("delivery to thread '{}' is uncertain ({:?}); reconcile before retrying", .0.pre_send.thread_id, .0.reason)]
    UncertainDelivery(Box<UncertainDelivery>),

    #[error("failed to spawn or communicate with t3 CLI: {0}")]
    ProcessIo(#[source] std::io::Error),
}

impl T3Error {
    /// Returns true only when delivery was **definitely not** attempted or accepted by T3
    /// (safe for the caller to retain the instruction as an unsent draft).
    pub fn is_definite_non_delivery(&self) -> bool {
        matches!(
            self,
            Self::InvalidIdentifier { .. }
                | Self::InvalidProjectSelector { .. }
                | Self::EmptyMessage
                | Self::NoLinkedThread
                | Self::InvalidLinkState { .. }
                | Self::LinkStoreIo(_)
                | Self::EnvironmentMismatch { .. }
                | Self::LinkProjectMismatch { .. }
                | Self::ThreadReadOnly { .. }
                | Self::ThreadArchived { .. }
                | Self::LinkChanged { .. }
                | Self::PendingQuestionBlocksSend { .. }
                | Self::QuestionThreadMismatch { .. }
                | Self::QuestionNoLongerPending { .. }
                | Self::QuestionChanged { .. }
                | Self::QuestionIdentityUnverifiable { .. }
                | Self::MultiplePendingQuestions { .. }
                | Self::CliNotFound
                | Self::ServerNotRunning
                | Self::ProjectNotFound
                | Self::ThreadNotFound { .. }
                | Self::UnsupportedCliSubcommand { .. }
                | Self::ServerToolMissing { .. }
        )
    }

    /// Returns the [`UncertainDelivery`] context if this error represents an unconfirmed
    /// mutating operation that must be reconciled before offering a retry.
    pub fn as_uncertain_delivery(&self) -> Option<&UncertainDelivery> {
        match self {
            Self::UncertainDelivery(u) => Some(u),
            _ => None,
        }
    }
}

/// Wire payload of `t3 thread show --json`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireThreadShow {
    pub thread: ThreadDetail,
    #[serde(default)]
    pub messages: Vec<ThreadMessage>,
    #[serde(default)]
    pub error: Option<String>,
}

/// Wire payload of `t3 thread send --wait --json` (exits 0, 1, or 2).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireThreadSendWait {
    pub thread_id: String,
    #[serde(default)]
    pub run_id: Option<String>,
    pub status: RunStatus,
    #[serde(default)]
    pub reply: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub output: Option<serde_json::Value>,
    #[serde(default)]
    pub request_id: Option<String>,
}

/// Wire payload of `t3 thread send --json` (without `--wait`).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireThreadSendEnqueue {
    pub thread_id: String,
    pub delivery: DeliveryKind,
    #[serde(default)]
    pub request_id: Option<String>,
    #[serde(default)]
    pub message_id: Option<String>,
    #[serde(default)]
    pub run_id: Option<String>,
    #[serde(default)]
    pub status: Option<RunStatus>,
}

/// Wire payload of `t3 project list --json` (accepts array or `{ projects: [...] }`).
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub(crate) enum WireProjectList {
    Array(Vec<ProjectSummary>),
    Wrapped { projects: Vec<ProjectSummary> },
}

impl fmt::Display for ThreadStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Self::Idle => "idle",
            Self::Preparing => "preparing",
            Self::Queued => "queued",
            Self::Starting => "starting",
            Self::Running => "running",
            Self::Waiting => "waiting",
            Self::Completed => "completed",
            Self::Interrupted => "interrupted",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::RolledBack => "rolled_back",
            Self::Unknown => "unknown",
        };
        f.write_str(s)
    }
}
