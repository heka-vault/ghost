//! T3 Code thread transport for Ghost's voice interface (`docs/design/ghost-voice-interface.md`).
//!
//! # Architecture
//!
//! [`T3Transport`] manages the single explicitly linked T3 Code destination thread and
//! communicates exclusively through the installed `t3` CLI binary:
//!
//! - **Explicit persistent link ([`LinkStore`], [`ThreadLink`])**: persists only opaque
//!   identifiers (`environment_id`, `project_id`, `thread_id`) and `linked_at` in a private
//!   `0600` JSON file written atomically. Ghost never auto-selects the newest thread or
//!   silently redirects based on window focus.
//! - **Project and thread listing**: [`T3Transport::list_threads`] queries
//!   `t3 thread list --project <id-or-path> --json` for an explicit [`ProjectSelector`];
//!   [`T3Transport::list_projects`] supports `t3 project list --json` when available and
//!   returns [`T3Error::UnsupportedCliSubcommand`] on CLI builds that lack it;
//!   [`T3Transport::list_projects_from_roots`] discovers projects from explicit workspace
//!   roots via `t3 thread list`; [`match_threads`] and [`select_thread_by_number`] provide
//!   deterministic voice/UI selection without auto-latest fallback.
//! - **Inspection**: [`T3Transport::inspect_linked`] and [`T3Transport::inspect_thread`]
//!   query `t3 thread show --messages <N> --json <thread>`, validate that the thread's
//!   `projectId` still matches the stored link, and derive [`PendingQuestionState`].
//! - **Safe sending on stdin**: [`T3Transport::send_to_linked`] verifies the exact linked
//!   thread first, re-checks `t3-link.json` immediately after preflight before spawning
//!   `t3 thread send` so a concurrent switch or unlink during `thread show` aborts with
//!   [`T3Error::LinkChanged`] (never redirecting to a replacement), refuses to send a new
//!   instruction if a pending question would hijack `t3 thread send`, pipes UTF-8 text strictly
//!   on `stdin` (`t3 thread send ... <thread> -`, never in `argv`), and distinguishes definite
//!   pre-delivery errors from [`T3Error::UncertainDelivery`] without blind retry.
//! - **Correlated question answering**: [`T3Transport::answer_pending_question`] checks that
//!   the target matches the linked thread, re-inspects that exact verified thread (never
//!   reloading `t3-link.json` to a replacement) to confirm the exact same single question
//!   (`request_id`) is still waiting, re-checks `t3-link.json` immediately before delivery, and
//!   with [`AnswerMode::Submit`] verifies `delivery == "answered"` and the returned `requestId`
//!   to detect races with answers entered in T3 Code.
//!
//! # Remaining CLI & File Races
//!
//! These checks close the async `t3 thread show` window, but `t3-link.json` reads/writes are
//! not locked across processes and `t3 thread show` + `t3 thread send` remain separate CLI
//! subprocesses without server-side compare-and-swap. A link switch/unlink after the
//! post-preflight check or a question change between `show` and `send` can still race with
//! delivery.
//! - **Reconciliation**: [`T3Transport::reconcile`] compares fresh `t3 thread show` state
//!   against the pre-send [`ThreadCursor`] captured inside [`UncertainDelivery`] before the
//!   caller decides whether to offer a retry.
//!
//! # Privacy & Security Guarantees
//!
//! - No private content (speech, instructions, answers, replies, or thread titles) is ever
//!   placed in `argv`, tracing logs, error messages, or persistent link state.
//! - No direct access to `~/.t3` auth files, tokens, or T3's SQLite database.

pub mod cli;
pub mod link;
pub mod types;

#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tracing::{info, warn};
use zeroize::Zeroizing;

pub use cli::{
    CliConfig, CliOutput, CliRequest, DEFAULT_ENQUEUE_TIMEOUT, DEFAULT_LIST_TIMEOUT,
    DEFAULT_MAX_OUTPUT_BYTES, DEFAULT_SHOW_TIMEOUT, DEFAULT_WAIT_TIMEOUT, ProcessCli, T3Cli,
};
pub use link::{DEFAULT_LINK_FILENAME, LINK_SCHEMA_VERSION, LinkStore};
pub use types::{
    AnswerMode, AnswerOutcome, AnswerReceipt, DeliveryKind, DiscoveredProject, DispatchReceipt,
    EnvironmentSummary, LOCAL_ENVIRONMENT_ID, LinkHealth, LinkedThreadInspection,
    MAX_IDENTIFIER_LEN, MessageRole, PendingQuestion, PendingQuestionRef, PendingQuestionState,
    ProjectSelector, ProjectSummary, QuestionChoice, Reconciliation, RunStatus, RunWaitOutcome,
    SendMode, SendOutcome, T3Error, ThreadCursor, ThreadDetail, ThreadLink, ThreadMatchResult,
    ThreadMessage, ThreadReply, ThreadSnapshot, ThreadStatus, ThreadSummary, UncertainDelivery,
    UncertainOperation, UncertaintyReason, match_threads, select_thread_by_number,
    validate_identifier,
};

use types::{WireProjectList, WireThreadSendEnqueue, WireThreadSendWait, WireThreadShow};

/// Default number of recent messages requested when inspecting a thread for pending context.
const CONTEXT_MESSAGES: usize = 3;

/// Snapshot of the persisted link store for staleness checks (exact link equality including
/// `linked_at`, so even re-linking the same thread from Settings invalidates older choices).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LinkSnapshot {
    None,
    Present(ThreadLink),
    Unreadable,
}

impl LinkSnapshot {
    pub(crate) fn thread_id(&self) -> Option<&str> {
        match self {
            Self::Present(link) => Some(&link.thread_id),
            Self::None | Self::Unreadable => None,
        }
    }
}

/// High-level coordinator for Ghost's T3 Code thread transport.
///
/// Cloneable and `Send + Sync` so voice, tray, and settings surfaces can share one handle.
#[derive(Clone)]
pub struct T3Transport {
    config: CliConfig,
    link_store: LinkStore,
    cli: Arc<dyn T3Cli>,
}

impl std::fmt::Debug for T3Transport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("T3Transport")
            .field("config", &self.config)
            .field("link_store", &self.link_store)
            .finish()
    }
}

impl T3Transport {
    /// Creates a transport backed by the real `t3` CLI subprocess runner ([`ProcessCli`]).
    pub fn new(config: CliConfig, link_store: LinkStore) -> Self {
        Self::with_cli(config, link_store, Arc::new(ProcessCli))
    }

    /// Creates a transport with a custom [`T3Cli`] implementation (for testing).
    pub fn with_cli(config: CliConfig, link_store: LinkStore, cli: Arc<dyn T3Cli>) -> Self {
        Self {
            config,
            link_store,
            cli,
        }
    }

    pub fn config(&self) -> &CliConfig {
        &self.config
    }

    pub fn link_store(&self) -> &LinkStore {
        &self.link_store
    }

    // --- Link management (explicit only; never auto-selects latest) -------------------------

    /// Returns the currently persisted explicit link, or `Ok(None)` if no thread is linked.
    pub fn current_link(&self) -> Result<Option<ThreadLink>, T3Error> {
        self.link_store.load()
    }

    /// Validates `target` against the live T3 server via `t3 thread show` and persists it as
    /// Ghost's single linked thread.
    ///
    /// Refuses if `target.environment_id` does not match this transport, if the thread does
    /// not exist, if its `projectId` disagrees with `target.project_id`, or if the thread is
    /// read-only or archived.
    pub async fn link_thread(&self, target: ThreadLink) -> Result<LinkedThreadInspection, T3Error> {
        let inspection = self.validate_link_target(&target).await?;
        self.link_store.save(&target)?;
        Ok(inspection)
    }

    /// Captures the current persisted link snapshot for staleness comparison.
    pub(crate) fn snapshot_link(&self) -> LinkSnapshot {
        match self.link_store.load() {
            Ok(Some(link)) => LinkSnapshot::Present(link),
            Ok(None) => LinkSnapshot::None,
            Err(_) => LinkSnapshot::Unreadable,
        }
    }

    /// Validates `target` against the live T3 server and persists it only if `t3-link.json`
    /// still matches `expected` both before and immediately after `t3 thread show`.
    ///
    /// Closes the async `thread show` window so a stale choice cannot overwrite a newer explicit
    /// link or unlink made through Settings or the tray. Does not claim filesystem atomicity
    /// across concurrent writers between the final read and rename.
    pub(crate) async fn link_thread_if_unchanged(
        &self,
        target: ThreadLink,
        expected: &LinkSnapshot,
    ) -> Result<LinkedThreadInspection, T3Error> {
        self.ensure_link_snapshot(expected)?;
        let inspection = self.validate_link_target(&target).await?;
        self.ensure_link_snapshot(expected)?;
        self.link_store.save(&target)?;
        Ok(inspection)
    }

    async fn validate_link_target(
        &self,
        target: &ThreadLink,
    ) -> Result<LinkedThreadInspection, T3Error> {
        target.validate()?;
        self.ensure_environment_matches(target)?;

        // Choosing a destination needs only its metadata.
        let snapshot = self.inspect_thread(&target.thread_id, 0).await?;
        if snapshot.thread.project_id != target.project_id {
            return Err(T3Error::LinkProjectMismatch {
                thread_id: target.thread_id.clone(),
                expected_project_id: target.project_id.clone(),
                actual_project_id: snapshot.thread.project_id,
            });
        }
        let health = classify_health(&snapshot.thread);
        match health {
            LinkHealth::ReadOnly => {
                return Err(T3Error::ThreadReadOnly {
                    thread_id: target.thread_id.clone(),
                });
            }
            LinkHealth::Archived => {
                return Err(T3Error::ThreadArchived {
                    thread_id: target.thread_id.clone(),
                });
            }
            LinkHealth::Ready => {}
        }

        Ok(LinkedThreadInspection {
            link: target.clone(),
            health,
            snapshot,
        })
    }

    /// Validates identifier syntax and persists `target` without contacting the T3 server.
    ///
    /// Intended for offline configuration/settings updates; the next live operation still
    /// validates the thread against T3.
    pub fn link_thread_unchecked(&self, target: ThreadLink) -> Result<ThreadLink, T3Error> {
        target.validate()?;
        self.ensure_environment_matches(&target)?;
        self.link_store.save(&target)?;
        Ok(target)
    }

    /// Explicitly clears the persisted thread link. Returns `true` if a link was removed.
    pub fn unlink(&self) -> Result<bool, T3Error> {
        self.link_store.clear()
    }

    // --- Discovery & listing (explicit, testable, never auto-latest) ------------------------

    /// Lists linked T3 Code environments via `t3 environment list --json`.
    pub async fn list_environments(&self) -> Result<Vec<EnvironmentSummary>, T3Error> {
        let mut args = vec!["environment".to_string(), "list".to_string()];
        self.config.push_base_dir(&mut args);
        args.push("--json".to_string());

        let out = self
            .cli
            .run(
                &self.config,
                CliRequest {
                    operation: "environment list",
                    args,
                    stdin: None,
                    timeout: self.config.list_timeout,
                },
            )
            .await?;

        if out.exit_code != Some(0) {
            return Err(classify_read_error(
                "environment list",
                &out,
                None,
                Some("environment list"),
            ));
        }

        let stdout = out.stdout_str()?;
        serde_json::from_str::<Vec<EnvironmentSummary>>(stdout).map_err(|_| {
            T3Error::ProtocolError {
                operation: "environment list",
            }
        })
    }

    /// Lists T3 Code projects via `t3 project list --json`.
    ///
    /// Note: The installed T3 CLI currently exposes `t3 project add|remove|rename` without a
    /// `list` subcommand; against such builds this method returns
    /// [`T3Error::UnsupportedCliSubcommand`] cleanly. Use [`Self::list_projects_from_roots`]
    /// to resolve explicit workspace roots through `t3 thread list --project <root> --json`.
    pub async fn list_projects(&self) -> Result<Vec<ProjectSummary>, T3Error> {
        let mut args = vec!["project".to_string(), "list".to_string()];
        self.config.push_base_dir(&mut args);
        args.push("--json".to_string());

        let out = self
            .cli
            .run(
                &self.config,
                CliRequest {
                    operation: "project list",
                    args,
                    stdin: None,
                    timeout: self.config.list_timeout,
                },
            )
            .await?;

        if out.exit_code != Some(0) {
            return Err(classify_read_error(
                "project list",
                &out,
                None,
                Some("project list"),
            ));
        }

        let stdout = out.stdout_str()?;
        // Some builds print usage help on stdout with exit 0 when an unknown subcommand is given.
        if looks_like_usage_help(stdout) {
            return Err(T3Error::UnsupportedCliSubcommand {
                subcommand: "project list",
            });
        }

        let parsed: WireProjectList =
            serde_json::from_str(stdout).map_err(|_| T3Error::ProtocolError {
                operation: "project list",
            })?;
        Ok(match parsed {
            WireProjectList::Array(v) => v,
            WireProjectList::Wrapped { projects } => projects,
        })
    }

    /// Lists non-subagent threads for an explicit project (`t3 thread list --project <...> --json`).
    ///
    /// Preserves the order returned by T3 (newest first) without ever selecting a default.
    pub async fn list_threads(
        &self,
        project: &ProjectSelector,
    ) -> Result<Vec<ThreadSummary>, T3Error> {
        let project_arg = project.to_cli_arg()?;
        let mut args = vec!["thread".to_string(), "list".to_string()];
        self.config.push_base_dir(&mut args);
        args.push("--project".to_string());
        args.push(project_arg);
        args.push("--json".to_string());

        let out = self
            .cli
            .run(
                &self.config,
                CliRequest {
                    operation: "thread list",
                    args,
                    stdin: None,
                    timeout: self.config.list_timeout,
                },
            )
            .await?;

        if out.exit_code != Some(0) {
            return Err(classify_read_error("thread list", &out, None, None));
        }

        let stdout = out.stdout_str()?;
        let threads: Vec<ThreadSummary> =
            serde_json::from_str(stdout).map_err(|_| T3Error::ProtocolError {
                operation: "thread list",
            })?;

        // Defensively exclude subagent threads even if a server/CLI version includes them.
        Ok(threads
            .into_iter()
            .filter(|t| t.relationship_to_parent.as_deref() != Some("subagent"))
            .collect())
    }

    /// Resolves threads for a list of explicit workspace roots using `t3 thread list --project`,
    /// deduplicating by canonical `projectId` when observed.
    ///
    /// Workspace roots not registered as T3 projects (`ProjectNotFound`) are skipped only if
    /// another root is not requested; wait — to remain explicit and predictable, this returns
    /// an error on server failures and returns entries for every registered root, skipping
    /// unregistered roots only via [`Self::list_projects_from_roots_best_effort`]? No: callers
    /// supply known project roots; returning all valid ones and propagating server/CLI errors
    /// while skipping `ProjectNotFound` roots cleanly supports scanning configured roots.
    pub async fn list_projects_from_roots(
        &self,
        roots: &[PathBuf],
    ) -> Result<Vec<DiscoveredProject>, T3Error> {
        let mut seen_projects = HashSet::new();
        let mut results = Vec::new();

        for root in roots {
            match self
                .list_threads(&ProjectSelector::Path(root.clone()))
                .await
            {
                Ok(threads) => {
                    let project_id = threads.first().map(|t| t.project_id.clone());
                    if let Some(pid) = &project_id
                        && !seen_projects.insert(pid.clone())
                    {
                        continue;
                    }
                    results.push(DiscoveredProject {
                        workspace_root: root.clone(),
                        project_id,
                        threads,
                    });
                }
                Err(T3Error::ProjectNotFound) => continue,
                Err(err) => return Err(err),
            }
        }

        Ok(results)
    }

    // --- Inspection -------------------------------------------------------------------------

    /// Inspects the currently linked thread and validates that its live `projectId` still
    /// matches the persisted link.
    pub async fn inspect_linked(&self, messages: usize) -> Result<LinkedThreadInspection, T3Error> {
        let link = self.require_link()?;
        self.inspect_target(&link, messages).await
    }

    /// Inspects a specific already-loaded [`ThreadLink`] target without reloading `t3-link.json`.
    async fn inspect_target(
        &self,
        link: &ThreadLink,
        messages: usize,
    ) -> Result<LinkedThreadInspection, T3Error> {
        let snapshot = self.inspect_thread(&link.thread_id, messages).await?;
        if snapshot.thread.project_id != link.project_id {
            return Err(T3Error::LinkProjectMismatch {
                thread_id: link.thread_id.clone(),
                expected_project_id: link.project_id.clone(),
                actual_project_id: snapshot.thread.project_id,
            });
        }
        let health = classify_health(&snapshot.thread);
        Ok(LinkedThreadInspection {
            link: link.clone(),
            health,
            snapshot,
        })
    }

    /// Inspects a specific thread by ID via `t3 thread show --messages <N> --json <thread>`.
    pub async fn inspect_thread(
        &self,
        thread_id: &str,
        messages: usize,
    ) -> Result<ThreadSnapshot, T3Error> {
        validate_identifier("thread_id", thread_id)?;

        let mut args = vec!["thread".to_string(), "show".to_string()];
        self.config.push_base_dir(&mut args);
        args.push("--messages".to_string());
        args.push(messages.to_string());
        args.push("--json".to_string());
        args.push(thread_id.to_string());

        let out = self
            .cli
            .run(
                &self.config,
                CliRequest {
                    operation: "thread show",
                    args,
                    stdin: None,
                    timeout: self.config.show_timeout,
                },
            )
            .await?;

        if out.exit_code != Some(0) {
            return Err(classify_read_error(
                "thread show",
                &out,
                Some(thread_id),
                None,
            ));
        }

        let stdout = out.stdout_str()?;
        let wire: WireThreadShow =
            serde_json::from_str(stdout).map_err(|_| T3Error::ProtocolError {
                operation: "thread show",
            })?;

        if wire.thread.thread_id != thread_id {
            return Err(T3Error::ProtocolError {
                operation: "thread show",
            });
        }

        let pending_question =
            derive_pending_question(&self.config.environment_id, &wire.thread, &wire.messages);

        Ok(ThreadSnapshot {
            thread: wire.thread,
            messages: wire.messages,
            error: wire.error,
            pending_question,
        })
    }

    // --- Sending instructions on stdin to exact linked thread -------------------------------

    /// Sends a new user instruction to the exact currently linked thread on `stdin`.
    ///
    /// # Guarantees
    /// - Refuses empty messages before invoking `t3`.
    /// - Validates the exact linked thread (`show`) before sending:
    ///   - Fails with [`T3Error::LinkChanged`] (definite non-delivery, no redirection) if
    ///     `t3-link.json` was switched or cleared while `thread show` was awaited.
    ///   - Fails with [`T3Error::LinkProjectMismatch`], [`T3Error::ThreadReadOnly`], or
    ///     [`T3Error::ThreadArchived`] if the link is broken or non-writable.
    ///   - Fails with [`T3Error::PendingQuestionBlocksSend`] if the thread is waiting on a
    ///     pending question, because `t3 thread send` would otherwise consume the instruction
    ///     as an answer to that question.
    /// - Pipes `text` strictly over `stdin` (`t3 thread send ... <thread> -`), never in `argv`.
    /// - Never blindly retries on failure or timeout; returns [`T3Error::UncertainDelivery`]
    ///   with the pre-send [`ThreadCursor`] whenever acceptance cannot be ruled out.
    ///
    /// # Remaining races
    /// Re-reading `t3-link.json` immediately after `thread show` closes the verification await
    /// window, but is not atomic with `t3 thread send` or concurrent link-file updates after
    /// the check.
    pub async fn send_to_linked(&self, text: &str, mode: SendMode) -> Result<SendOutcome, T3Error> {
        if text.trim().is_empty() {
            return Err(T3Error::EmptyMessage);
        }
        let link = self.require_link()?;
        self.send_checked(link, text, mode).await
    }

    /// [`Self::send_to_linked`], bound to the thread the caller already holds. Refuses with
    /// [`T3Error::LinkChanged`] (definite non-delivery) when `t3-link.json` names any other
    /// thread, so a draft written for one thread can never be sent to another.
    pub async fn send_to(
        &self,
        expected: &ThreadLink,
        text: &str,
        mode: SendMode,
    ) -> Result<SendOutcome, T3Error> {
        if text.trim().is_empty() {
            return Err(T3Error::EmptyMessage);
        }
        let link = self.require_link()?;
        if !link.same_target(expected) {
            return Err(T3Error::LinkChanged {
                expected_thread_id: Some(expected.thread_id.clone()),
                current_thread_id: Some(link.thread_id),
            });
        }
        self.send_checked(link, text, mode).await
    }

    async fn send_checked(
        &self,
        link: ThreadLink,
        text: &str,
        mode: SendMode,
    ) -> Result<SendOutcome, T3Error> {
        let inspection = match self.inspect_target(&link, CONTEXT_MESSAGES).await {
            Ok(inspection) => {
                self.ensure_link_unchanged(&link)?;
                inspection
            }
            Err(err) => {
                self.ensure_link_unchanged(&link)?;
                return Err(err);
            }
        };
        match inspection.health {
            LinkHealth::Ready => {}
            LinkHealth::ReadOnly => {
                return Err(T3Error::ThreadReadOnly {
                    thread_id: link.thread_id,
                });
            }
            LinkHealth::Archived => {
                return Err(T3Error::ThreadArchived {
                    thread_id: link.thread_id,
                });
            }
        }

        if inspection.snapshot.pending_question.is_pending() {
            return Err(T3Error::PendingQuestionBlocksSend {
                thread_id: link.thread_id,
                pending: Box::new(inspection.snapshot.pending_question),
            });
        }

        let pre_send = inspection.snapshot.cursor();

        let mut args = vec!["thread".to_string(), "send".to_string()];
        self.config.push_base_dir(&mut args);
        if mode == SendMode::Wait {
            args.push("--wait".to_string());
        }
        args.push("--json".to_string());
        args.push(link.thread_id.clone());
        args.push("-".to_string());

        let timeout = match mode {
            SendMode::Wait => self.config.wait_timeout,
            SendMode::Enqueue => self.config.enqueue_timeout,
        };

        let out = match self
            .cli
            .run(
                &self.config,
                CliRequest {
                    operation: "thread send",
                    args,
                    stdin: Some(Zeroizing::new(text.to_string())),
                    timeout,
                },
            )
            .await
        {
            Ok(out) => out,
            Err(T3Error::CliTimeout { .. }) => {
                return Err(uncertain(
                    UncertainOperation::SendInstruction,
                    pre_send,
                    UncertaintyReason::Timeout,
                ));
            }
            Err(T3Error::CliOutputLimitExceeded { .. }) => {
                return Err(uncertain(
                    UncertainOperation::SendInstruction,
                    pre_send,
                    UncertaintyReason::OutputLimitExceeded,
                ));
            }
            Err(err) => return Err(err),
        };

        match mode {
            SendMode::Enqueue => self.parse_send_enqueue_output(&link, pre_send, out),
            SendMode::Wait => {
                self.parse_send_wait_output(
                    &link,
                    pre_send,
                    UncertainOperation::SendInstruction,
                    out,
                )
                .await
            }
        }
    }

    // --- Answering a specific still-pending question ----------------------------------------

    /// Answers a specific pending question only if it matches the currently linked thread AND
    /// is still the exact single pending question right before sending.
    ///
    /// # Race protection
    /// 1. Rejects immediately with [`T3Error::QuestionThreadMismatch`] if `question` belongs
    ///    to a different environment, project, or thread than the active link.
    /// 2. Re-inspects that exact verified target (`t3 thread show` on `link.thread_id`, never
    ///    reloading `t3-link.json` to a replacement) and immediately re-checks `t3-link.json`
    ///    before delivery:
    ///    - Rejects with [`T3Error::LinkChanged`] (definite non-delivery) if `t3-link.json`
    ///      was switched or cleared while `thread show` was awaited.
    ///    - Rejects with [`T3Error::QuestionNoLongerPending`] if answered elsewhere.
    ///    - Rejects with [`T3Error::MultiplePendingQuestions`] if >1 questions are pending.
    ///    - Rejects with [`T3Error::QuestionChanged`] if a different `request_id` (or run) is
    ///      now pending.
    ///    - Rejects with [`T3Error::QuestionIdentityUnverifiable`] if a specific `request_id`
    ///      was expected but the server did not report `pendingQuestionRequestIds`.
    /// 3. Sends `answer` strictly on `stdin` (`-`), never in `argv`.
    /// 4. In [`AnswerMode::Submit`], inspects T3's JSON receipt to confirm
    ///    `delivery == "answered"` AND exact `requestId` match, surfacing
    ///    [`T3Error::AnswerRacedToNewTurn`] or [`T3Error::AnsweredDifferentRequest`] if a
    ///    race occurred between pre-check and send.
    ///
    /// # Remaining races
    /// Because `t3 thread show` and `t3 thread send` are separate CLI calls and `t3-link.json`
    /// is not locked across processes, a link change or question resolution occurring after the
    /// post-preflight check and before `t3 thread send` completes is not atomic with delivery.
    pub async fn answer_pending_question(
        &self,
        question: &PendingQuestionRef,
        answer: &str,
        mode: AnswerMode,
    ) -> Result<AnswerOutcome, T3Error> {
        if answer.trim().is_empty() {
            return Err(T3Error::EmptyMessage);
        }
        validate_identifier("environment_id", &question.environment_id)?;
        validate_identifier("project_id", &question.project_id)?;
        validate_identifier("thread_id", &question.thread_id)?;
        if let Some(req_id) = &question.request_id {
            validate_identifier("request_id", req_id)?;
        }

        let link = self.require_link()?;
        if question.environment_id != link.environment_id
            || question.project_id != link.project_id
            || question.thread_id != link.thread_id
        {
            return Err(T3Error::QuestionThreadMismatch {
                expected_thread_id: link.thread_id,
                actual_thread_id: question.thread_id.clone(),
            });
        }

        // Re-inspect the exact verified link target (never reloading `t3-link.json` to another
        // thread) and verify the persisted link has not changed before delivering the answer.
        let inspection = match self.inspect_target(&link, CONTEXT_MESSAGES).await {
            Ok(inspection) => {
                self.ensure_link_unchanged(&link)?;
                inspection
            }
            Err(err) => {
                self.ensure_link_unchanged(&link)?;
                return Err(err);
            }
        };
        match inspection.health {
            LinkHealth::Ready => {}
            LinkHealth::ReadOnly => {
                return Err(T3Error::ThreadReadOnly {
                    thread_id: link.thread_id,
                });
            }
            LinkHealth::Archived => {
                return Err(T3Error::ThreadArchived {
                    thread_id: link.thread_id,
                });
            }
        }
        let snapshot = inspection.snapshot;
        let expected_request_id = verify_question_still_pending(question, &snapshot)?;
        let pre_send = snapshot.cursor();

        let mut args = vec!["thread".to_string(), "send".to_string()];
        self.config.push_base_dir(&mut args);
        if mode == AnswerMode::SubmitAndWait {
            args.push("--wait".to_string());
        }
        args.push("--json".to_string());
        args.push(link.thread_id.clone());
        args.push("-".to_string());

        let timeout = match mode {
            AnswerMode::Submit => self.config.enqueue_timeout,
            AnswerMode::SubmitAndWait => self.config.wait_timeout,
        };

        let op = UncertainOperation::AnswerQuestion {
            expected_request_id: expected_request_id.clone(),
        };

        let out = match self
            .cli
            .run(
                &self.config,
                CliRequest {
                    operation: "thread send",
                    args,
                    stdin: Some(Zeroizing::new(answer.to_string())),
                    timeout,
                },
            )
            .await
        {
            Ok(out) => out,
            Err(T3Error::CliTimeout { .. }) => {
                return Err(uncertain(op, pre_send, UncertaintyReason::Timeout));
            }
            Err(T3Error::CliOutputLimitExceeded { .. }) => {
                return Err(uncertain(
                    op,
                    pre_send,
                    UncertaintyReason::OutputLimitExceeded,
                ));
            }
            Err(err) => return Err(err),
        };

        match mode {
            AnswerMode::Submit => {
                self.parse_answer_submit_output(&link, pre_send, expected_request_id, out)
            }
            AnswerMode::SubmitAndWait => {
                let outcome = self
                    .parse_send_wait_output(&link, pre_send, op, out)
                    .await?;
                match outcome {
                    SendOutcome::Replied(reply) => Ok(AnswerOutcome::Replied(reply)),
                    SendOutcome::PendingQuestion {
                        thread_id,
                        project_id,
                        run_id,
                        pending,
                    } => Ok(AnswerOutcome::PendingQuestion {
                        thread_id,
                        project_id,
                        run_id,
                        pending,
                    }),
                    SendOutcome::Dispatched(_) => Err(T3Error::ProtocolError {
                        operation: "thread send",
                    }),
                }
            }
        }
    }

    // --- Reconciliation & explicit polling --------------------------------------------------

    /// Reconciles an [`UncertainDelivery`] against fresh `t3 thread show` state so callers
    /// can inform the operator without blindly retrying a potentially accepted turn or answer.
    pub async fn reconcile(
        &self,
        uncertain_delivery: &UncertainDelivery,
    ) -> Result<Reconciliation, T3Error> {
        let pre = &uncertain_delivery.pre_send;
        let snapshot = self
            .inspect_thread(&pre.thread_id, CONTEXT_MESSAGES.max(5))
            .await?;

        if snapshot.thread.project_id != pre.project_id {
            return Err(T3Error::LinkProjectMismatch {
                thread_id: pre.thread_id.clone(),
                expected_project_id: pre.project_id.clone(),
                actual_project_id: snapshot.thread.project_id,
            });
        }

        match &uncertain_delivery.operation {
            UncertainOperation::AnswerQuestion {
                expected_request_id,
            } => Ok(reconcile_answer(expected_request_id.as_deref(), snapshot)),
            UncertainOperation::SendInstruction => Ok(reconcile_send(pre, snapshot)),
        }
    }

    /// Explicitly polls `t3 thread show` until `run_id` reaches a terminal state, pauses on a
    /// pending question, or exceeds `timeout`.
    ///
    /// Useful after [`SendMode::Enqueue`] or [`AnswerMode::Submit`] when the caller wants
    /// confirmed delivery/answer identity first and then wants to wait for the reply.
    pub async fn wait_for_run(
        &self,
        thread_id: &str,
        run_id: &str,
        poll_interval: Duration,
        timeout: Duration,
    ) -> Result<RunWaitOutcome, T3Error> {
        validate_identifier("thread_id", thread_id)?;
        validate_identifier("run_id", run_id)?;
        let deadline = Instant::now() + timeout;
        let interval = poll_interval.max(Duration::from_millis(50));

        loop {
            let snapshot = self
                .inspect_thread(thread_id, CONTEXT_MESSAGES.max(5))
                .await?;

            if snapshot.pending_question.is_pending() {
                let pending = snapshot.pending_question.clone();
                return Ok(RunWaitOutcome::PendingQuestion { snapshot, pending });
            }

            let target_is_active = snapshot.thread.active_run_id.as_deref() == Some(run_id);
            let target_is_latest = snapshot.thread.latest_run_id.as_deref() == Some(run_id);

            if !target_is_active && target_is_latest {
                match snapshot.thread.status {
                    ThreadStatus::Completed => {
                        let reply = snapshot
                            .messages
                            .iter()
                            .rev()
                            .find(|m| {
                                m.role == MessageRole::Assistant
                                    && m.run_id.as_deref() == Some(run_id)
                            })
                            .or_else(|| snapshot.latest_assistant_message())
                            .map(|m| m.text.clone());
                        return Ok(RunWaitOutcome::Completed { snapshot, reply });
                    }
                    s if s.is_terminal_failure() => {
                        let error = snapshot.error.clone();
                        return Ok(RunWaitOutcome::Failed {
                            snapshot,
                            status: s,
                            error,
                        });
                    }
                    _ => {}
                }
            }

            if Instant::now() >= deadline {
                return Ok(RunWaitOutcome::TimedOut {
                    last_snapshot: snapshot,
                });
            }
            tokio::time::sleep(interval).await;
        }
    }

    // --- Internal helpers -------------------------------------------------------------------

    fn require_link(&self) -> Result<ThreadLink, T3Error> {
        let link = self.link_store.load()?.ok_or(T3Error::NoLinkedThread)?;
        self.ensure_environment_matches(&link)?;
        Ok(link)
    }

    fn ensure_environment_matches(&self, link: &ThreadLink) -> Result<(), T3Error> {
        if link.environment_id != self.config.environment_id {
            return Err(T3Error::EnvironmentMismatch {
                expected: self.config.environment_id.clone(),
                actual: link.environment_id.clone(),
            });
        }
        Ok(())
    }

    /// Ensures `t3-link.json` still points to the exact verified target `(environment_id,
    /// project_id, thread_id)` before delivery. Returns [`T3Error::LinkChanged`] (definite
    /// non-delivery) if the link was switched or removed.
    fn ensure_link_unchanged(&self, expected: &ThreadLink) -> Result<(), T3Error> {
        match self.link_store.load()? {
            Some(current) if current.same_target(expected) => Ok(()),
            Some(current) => Err(T3Error::LinkChanged {
                expected_thread_id: Some(expected.thread_id.clone()),
                current_thread_id: Some(current.thread_id),
            }),
            None => Err(T3Error::LinkChanged {
                expected_thread_id: Some(expected.thread_id.clone()),
                current_thread_id: None,
            }),
        }
    }

    fn ensure_link_snapshot(&self, expected: &LinkSnapshot) -> Result<(), T3Error> {
        let current = match self.link_store.load() {
            Ok(Some(link)) => LinkSnapshot::Present(link),
            Ok(None) => LinkSnapshot::None,
            Err(T3Error::InvalidLinkState { .. }) if *expected == LinkSnapshot::Unreadable => {
                return Ok(());
            }
            Err(err) => return Err(err),
        };
        if &current == expected {
            return Ok(());
        }
        Err(T3Error::LinkChanged {
            expected_thread_id: expected.thread_id().map(str::to_string),
            current_thread_id: current.thread_id().map(str::to_string),
        })
    }

    fn parse_send_enqueue_output(
        &self,
        link: &ThreadLink,
        pre_send: ThreadCursor,
        out: CliOutput,
    ) -> Result<SendOutcome, T3Error> {
        if out.exit_code != Some(0) {
            return Err(classify_mutating_error(
                &out,
                &link.thread_id,
                UncertainOperation::SendInstruction,
                pre_send,
            ));
        }

        let stdout = match out.stdout_str() {
            Ok(s) => s,
            Err(_) => {
                return Err(uncertain(
                    UncertainOperation::SendInstruction,
                    pre_send,
                    UncertaintyReason::MalformedResponse,
                ));
            }
        };

        let wire: WireThreadSendEnqueue = match serde_json::from_str(stdout) {
            Ok(w) => w,
            Err(_) => {
                return Err(uncertain(
                    UncertainOperation::SendInstruction,
                    pre_send,
                    UncertaintyReason::MalformedResponse,
                ));
            }
        };

        if wire.thread_id != link.thread_id {
            return Err(uncertain(
                UncertainOperation::SendInstruction,
                pre_send,
                UncertaintyReason::MalformedResponse,
            ));
        }

        // If a pending question appeared in the race window between pre-check and send,
        // `t3 thread send` answered that question instead of starting a turn.
        if wire.delivery == DeliveryKind::Answered {
            return Err(uncertain(
                UncertainOperation::SendInstruction,
                pre_send,
                UncertaintyReason::RacedIntoQuestionAnswer {
                    request_id: wire.request_id.unwrap_or_default(),
                },
            ));
        }

        let (Some(message_id), Some(run_id), Some(status)) =
            (wire.message_id, wire.run_id, wire.status)
        else {
            return Err(uncertain(
                UncertainOperation::SendInstruction,
                pre_send,
                UncertaintyReason::MalformedResponse,
            ));
        };

        info!(
            thread_id = %link.thread_id,
            run_id = %run_id,
            delivery = ?wire.delivery,
            "t3: dispatched instruction to linked thread"
        );

        Ok(SendOutcome::Dispatched(DispatchReceipt {
            thread_id: link.thread_id.clone(),
            project_id: link.project_id.clone(),
            message_id,
            run_id,
            status,
            delivery: wire.delivery,
        }))
    }

    async fn parse_send_wait_output(
        &self,
        link: &ThreadLink,
        pre_send: ThreadCursor,
        op: UncertainOperation,
        out: CliOutput,
    ) -> Result<SendOutcome, T3Error> {
        let parsed_wait = out
            .stdout_str()
            .ok()
            .and_then(|s| serde_json::from_str::<WireThreadSendWait>(s).ok());

        // Exit code 2 is T3's documented "waiting for an answer" status (`ThreadNeedsInputError`).
        if out.exit_code == Some(2) {
            let run_id = parsed_wait.as_ref().and_then(|w| w.run_id.clone());
            let wire_request_id = parsed_wait.as_ref().and_then(|w| w.request_id.clone());
            let pending = self
                .fetch_pending_after_wait(link, run_id.clone(), wire_request_id)
                .await;
            info!(
                thread_id = %link.thread_id,
                run_id = ?run_id,
                "t3: run paused waiting for operator answer"
            );
            return Ok(SendOutcome::PendingQuestion {
                thread_id: link.thread_id.clone(),
                project_id: link.project_id.clone(),
                run_id,
                pending,
            });
        }

        // Exit code 0: completed (or waiting if reported cleanly in JSON).
        if out.exit_code == Some(0) {
            let Some(wire) = parsed_wait else {
                return Err(uncertain(
                    op,
                    pre_send,
                    UncertaintyReason::MalformedResponse,
                ));
            };
            if wire.thread_id != link.thread_id {
                return Err(uncertain(
                    op,
                    pre_send,
                    UncertaintyReason::MalformedResponse,
                ));
            }
            if wire.status == RunStatus::Waiting {
                let pending = self
                    .fetch_pending_after_wait(link, wire.run_id.clone(), wire.request_id)
                    .await;
                return Ok(SendOutcome::PendingQuestion {
                    thread_id: link.thread_id.clone(),
                    project_id: link.project_id.clone(),
                    run_id: wire.run_id,
                    pending,
                });
            }
            if wire.status.is_failure() {
                return Err(T3Error::RunFailed {
                    thread_id: link.thread_id.clone(),
                    run_id: wire.run_id,
                    status: wire.status,
                    error: wire.error,
                });
            }
            info!(
                thread_id = %link.thread_id,
                run_id = ?wire.run_id,
                status = ?wire.status,
                "t3: turn completed"
            );
            return Ok(SendOutcome::Replied(ThreadReply {
                thread_id: link.thread_id.clone(),
                project_id: link.project_id.clone(),
                run_id: wire.run_id,
                text: wire.reply,
                structured_output: wire.output,
            }));
        }

        // Exit code 1 with structured run-ended JSON (`ThreadRunEndedError`): delivery occurred
        // and the run definitively stopped with failure.
        if let Some(wire) = parsed_wait
            && wire.thread_id == link.thread_id
            && wire.status.is_failure()
        {
            return Err(T3Error::RunFailed {
                thread_id: link.thread_id.clone(),
                run_id: wire.run_id,
                status: wire.status,
                error: wire.error,
            });
        }

        Err(classify_mutating_error(&out, &link.thread_id, op, pre_send))
    }

    fn parse_answer_submit_output(
        &self,
        link: &ThreadLink,
        pre_send: ThreadCursor,
        expected_request_id: Option<String>,
        out: CliOutput,
    ) -> Result<AnswerOutcome, T3Error> {
        let op = UncertainOperation::AnswerQuestion {
            expected_request_id: expected_request_id.clone(),
        };

        if out.exit_code != Some(0) {
            return Err(classify_mutating_error(&out, &link.thread_id, op, pre_send));
        }

        let stdout = match out.stdout_str() {
            Ok(s) => s,
            Err(_) => {
                return Err(uncertain(
                    op,
                    pre_send,
                    UncertaintyReason::MalformedResponse,
                ));
            }
        };

        let wire: WireThreadSendEnqueue = match serde_json::from_str(stdout) {
            Ok(w) => w,
            Err(_) => {
                return Err(uncertain(
                    op,
                    pre_send,
                    UncertaintyReason::MalformedResponse,
                ));
            }
        };

        if wire.thread_id != link.thread_id {
            return Err(uncertain(
                op,
                pre_send,
                UncertaintyReason::MalformedResponse,
            ));
        }

        if wire.delivery != DeliveryKind::Answered {
            // Race: the question was answered elsewhere between pre-check `show` and `send`,
            // so `t3 thread send` dispatched the answer as a brand new turn.
            return Err(T3Error::AnswerRacedToNewTurn {
                thread_id: link.thread_id.clone(),
                expected_request_id,
                run_id: wire.run_id.unwrap_or_default(),
                message_id: wire.message_id.unwrap_or_default(),
                delivery: wire.delivery,
            });
        }

        let Some(actual_request_id) = wire.request_id else {
            return Err(uncertain(
                op,
                pre_send,
                UncertaintyReason::MalformedResponse,
            ));
        };

        if let Some(expected) = expected_request_id
            && actual_request_id != expected
        {
            return Err(T3Error::AnsweredDifferentRequest {
                thread_id: link.thread_id.clone(),
                expected_request_id: expected,
                actual_request_id,
            });
        }

        info!(
            thread_id = %link.thread_id,
            request_id = %actual_request_id,
            "t3: answered pending question on linked thread"
        );

        Ok(AnswerOutcome::Answered(AnswerReceipt {
            thread_id: link.thread_id.clone(),
            project_id: link.project_id.clone(),
            request_id: actual_request_id,
        }))
    }

    async fn fetch_pending_after_wait(
        &self,
        link: &ThreadLink,
        run_id: Option<String>,
        fallback_request_id: Option<String>,
    ) -> PendingQuestionState {
        match self.inspect_thread(&link.thread_id, CONTEXT_MESSAGES).await {
            Ok(snapshot) if snapshot.pending_question.is_pending() => snapshot.pending_question,
            Ok(snapshot) => {
                let latest_assistant_context =
                    snapshot.latest_assistant_message().map(|m| m.text.clone());
                PendingQuestionState::Single(PendingQuestion {
                    reference: PendingQuestionRef {
                        environment_id: link.environment_id.clone(),
                        project_id: link.project_id.clone(),
                        thread_id: link.thread_id.clone(),
                        request_id: fallback_request_id,
                        run_id: run_id
                            .or(snapshot.thread.active_run_id)
                            .or(snapshot.thread.latest_run_id),
                    },
                    prompt: None,
                    choices: Vec::new(),
                    latest_assistant_context,
                })
            }
            Err(_) => {
                warn!(
                    thread_id = %link.thread_id,
                    "t3: failed to inspect thread after exit code 2; returning minimal pending ref"
                );
                PendingQuestionState::Single(PendingQuestion {
                    reference: PendingQuestionRef {
                        environment_id: link.environment_id.clone(),
                        project_id: link.project_id.clone(),
                        thread_id: link.thread_id.clone(),
                        request_id: fallback_request_id,
                        run_id,
                    },
                    prompt: None,
                    choices: Vec::new(),
                    latest_assistant_context: None,
                })
            }
        }
    }
}

fn classify_health(thread: &ThreadDetail) -> LinkHealth {
    if thread.read_only {
        LinkHealth::ReadOnly
    } else if thread.archived {
        LinkHealth::Archived
    } else {
        LinkHealth::Ready
    }
}

fn derive_pending_question(
    environment_id: &str,
    thread: &ThreadDetail,
    messages: &[ThreadMessage],
) -> PendingQuestionState {
    let count = thread
        .pending_request_count
        .max(thread.pending_question_request_ids.len() as u64);

    if count == 0 {
        return PendingQuestionState::None;
    }

    if count > 1 || thread.pending_question_request_ids.len() > 1 {
        return PendingQuestionState::Multiple {
            count,
            request_ids: thread.pending_question_request_ids.clone(),
        };
    }

    let structured = thread
        .pending_questions
        .as_ref()
        .and_then(|qs| if qs.len() == 1 { qs.first() } else { None });

    let request_id = thread
        .pending_question_request_ids
        .first()
        .cloned()
        .or_else(|| structured.and_then(|q| q.request_id.clone()));

    let latest_assistant_context = messages
        .iter()
        .rev()
        .find(|m| m.role == MessageRole::Assistant)
        .map(|m| m.text.clone());

    PendingQuestionState::Single(PendingQuestion {
        reference: PendingQuestionRef {
            environment_id: environment_id.to_string(),
            project_id: thread.project_id.clone(),
            thread_id: thread.thread_id.clone(),
            request_id,
            run_id: thread
                .active_run_id
                .clone()
                .or_else(|| thread.latest_run_id.clone()),
        },
        prompt: structured.and_then(|q| q.prompt.clone()),
        choices: structured.map(|q| q.choices.clone()).unwrap_or_default(),
        latest_assistant_context,
    })
}

/// Verifies that `expected` still refers to the single pending question in `snapshot`.
/// Returns the verified `expected_request_id` (if known) for post-send receipt verification.
fn verify_question_still_pending(
    expected: &PendingQuestionRef,
    snapshot: &ThreadSnapshot,
) -> Result<Option<String>, T3Error> {
    let thread_id = expected.thread_id.clone();

    match &snapshot.pending_question {
        PendingQuestionState::None => Err(T3Error::QuestionNoLongerPending {
            thread_id,
            expected_request_id: expected.request_id.clone(),
        }),
        PendingQuestionState::Multiple { count, request_ids } => {
            Err(T3Error::MultiplePendingQuestions {
                thread_id,
                count: *count,
                request_ids: request_ids.clone(),
            })
        }
        PendingQuestionState::Single(current) => {
            if let Some(exp_req) = &expected.request_id {
                match &current.reference.request_id {
                    Some(cur_req) if cur_req == exp_req => Ok(Some(exp_req.clone())),
                    Some(cur_req) => Err(T3Error::QuestionChanged {
                        thread_id,
                        expected_request_id: Some(exp_req.clone()),
                        current_request_id: Some(cur_req.clone()),
                    }),
                    None => Err(T3Error::QuestionIdentityUnverifiable {
                        thread_id,
                        expected_request_id: exp_req.clone(),
                    }),
                }
            } else {
                if let (Some(exp_run), Some(cur_run)) =
                    (&expected.run_id, &current.reference.run_id)
                    && exp_run != cur_run
                {
                    return Err(T3Error::QuestionChanged {
                        thread_id,
                        expected_request_id: None,
                        current_request_id: current.reference.request_id.clone(),
                    });
                }
                Ok(current.reference.request_id.clone())
            }
        }
    }
}

fn reconcile_send(pre: &ThreadCursor, snapshot: ThreadSnapshot) -> Reconciliation {
    let changed = snapshot.thread.run_count > pre.run_count
        || snapshot.thread.item_count > pre.item_count
        || snapshot.thread.latest_run_id != pre.latest_run_id
        || snapshot.thread.active_run_id != pre.active_run_id
        || snapshot.thread.status != pre.status
        || snapshot.thread.updated_at != pre.updated_at;

    if !changed {
        return Reconciliation::NoStateChangeObserved { snapshot };
    }

    if snapshot.pending_question.is_pending() {
        let pending = snapshot.pending_question.clone();
        return Reconciliation::ObservedPendingQuestion { snapshot, pending };
    }

    if snapshot.thread.status.is_active() {
        return Reconciliation::ObservedInProgress { snapshot };
    }

    if snapshot.thread.status == ThreadStatus::Completed {
        let latest_reply = snapshot.latest_assistant_message().map(|m| m.text.clone());
        return Reconciliation::ObservedCompleted {
            snapshot,
            latest_reply,
        };
    }

    if snapshot.thread.status.is_terminal_failure() {
        let error = snapshot.error.clone();
        return Reconciliation::ObservedFailed { snapshot, error };
    }

    Reconciliation::ObservedStateChanged { snapshot }
}

fn reconcile_answer(expected_request_id: Option<&str>, snapshot: ThreadSnapshot) -> Reconciliation {
    match &snapshot.pending_question {
        PendingQuestionState::Single(current) => {
            let same_request = match (expected_request_id, current.reference.request_id.as_deref())
            {
                (Some(exp), Some(cur)) => exp == cur,
                (None, _) => true,
                (Some(_), None) => false,
            };
            if same_request {
                let pending = current.clone();
                Reconciliation::QuestionStillPending { snapshot, pending }
            } else {
                let pending = snapshot.pending_question.clone();
                Reconciliation::ObservedPendingQuestion { snapshot, pending }
            }
        }
        PendingQuestionState::Multiple { .. } => {
            let pending = snapshot.pending_question.clone();
            Reconciliation::ObservedPendingQuestion { snapshot, pending }
        }
        PendingQuestionState::None => {
            if snapshot.thread.status.is_active() {
                Reconciliation::ObservedInProgress { snapshot }
            } else if snapshot.thread.status == ThreadStatus::Completed {
                let latest_reply = snapshot.latest_assistant_message().map(|m| m.text.clone());
                Reconciliation::ObservedCompleted {
                    snapshot,
                    latest_reply,
                }
            } else {
                Reconciliation::QuestionNoLongerPending { snapshot }
            }
        }
    }
}

fn uncertain(
    operation: UncertainOperation,
    pre_send: ThreadCursor,
    reason: UncertaintyReason,
) -> T3Error {
    T3Error::UncertainDelivery(Box::new(UncertainDelivery {
        operation,
        pre_send,
        reason,
    }))
}

fn looks_like_usage_help(text: &str) -> bool {
    text.contains("USAGE") && text.contains("SUBCOMMANDS")
}

/// Classifies errors from non-mutating (`list`, `show`) CLI commands.
fn classify_read_error(
    operation: &'static str,
    out: &CliOutput,
    thread_id: Option<&str>,
    subcommand_if_optional: Option<&'static str>,
) -> T3Error {
    if out.exit_code == Some(127) {
        return T3Error::CliNotFound;
    }

    let stderr = out.stderr_lossy();
    let stdout = String::from_utf8_lossy(&out.stdout);

    if let Some(sub) = subcommand_if_optional
        && (looks_like_usage_help(&stderr)
            || looks_like_usage_help(&stdout)
            || stderr.contains("Unknown command")
            || stderr.contains("unknown subcommand")
            || stderr.contains("Expected one of"))
    {
        return T3Error::UnsupportedCliSubcommand { subcommand: sub };
    }

    if stderr.contains("No running T3 Code server") {
        return T3Error::ServerNotRunning;
    }
    if stderr.contains("Could not reach the T3 Code server") {
        return T3Error::ServerUnreachable;
    }
    if stderr.contains("No T3 Code project matches") {
        return T3Error::ProjectNotFound;
    }
    if stderr.contains("has no ") && stderr.contains(" tool.") {
        return T3Error::ServerToolMissing { operation };
    }
    if stderr.contains("is not a thread id") {
        return T3Error::InvalidIdentifier {
            kind: "thread_id",
            reason: "rejected by t3 CLI",
        };
    }
    if let Some(tid) = thread_id {
        let lower = stderr.to_lowercase();
        if lower.contains("not found") || lower.contains("does not exist") {
            return T3Error::ThreadNotFound {
                thread_id: tid.to_string(),
            };
        }
    }

    T3Error::CliFailed {
        operation,
        code: out.exit_code,
    }
}

/// Classifies errors from mutating (`send` / `answer`) CLI commands.
///
/// Only failures proven to happen **before** the T3 server could accept the turn/answer are
/// returned as definite errors. Reachability failures, unexpected exit codes, and signal
/// terminations become [`T3Error::UncertainDelivery`] so callers reconcile before retrying.
fn classify_mutating_error(
    out: &CliOutput,
    thread_id: &str,
    operation: UncertainOperation,
    pre_send: ThreadCursor,
) -> T3Error {
    if out.exit_code == Some(127) {
        return T3Error::CliNotFound;
    }

    let stderr = out.stderr_lossy();

    // Definite pre-delivery failures verified against `binCli-*.mjs`:
    if stderr.contains("No running T3 Code server") {
        return T3Error::ServerNotRunning;
    }
    if stderr.contains("The message is empty") {
        return T3Error::EmptyMessage;
    }
    if stderr.contains("is not a thread id") {
        return T3Error::InvalidIdentifier {
            kind: "thread_id",
            reason: "rejected by t3 CLI",
        };
    }
    if stderr.contains("has no ") && stderr.contains(" tool.") {
        return T3Error::ServerToolMissing {
            operation: "thread send",
        };
    }
    if stderr.contains("is waiting on ") && stderr.contains(" questions.") {
        return T3Error::MultiplePendingQuestions {
            thread_id: thread_id.to_string(),
            count: 2,
            request_ids: Vec::new(),
        };
    }
    let lower = stderr.to_lowercase();
    if lower.contains("thread") && (lower.contains("not found") || lower.contains("does not exist"))
    {
        return T3Error::ThreadNotFound {
            thread_id: thread_id.to_string(),
        };
    }

    // Anything else during a mutating command might have occurred after T3 accepted the request.
    if stderr.contains("Could not reach the T3 Code server") {
        return uncertain(operation, pre_send, UncertaintyReason::ServerUnreachable);
    }

    uncertain(
        operation,
        pre_send,
        UncertaintyReason::UnexpectedExit {
            code: out.exit_code,
        },
    )
}
