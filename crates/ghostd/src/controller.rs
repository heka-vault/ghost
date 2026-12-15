//! `ghost_api::Controller` for the desktop app (`Daemon`'s controller methods): what the
//! control API may ask of the running daemon. Every method is safe to call at any time;
//! before `run` has built the parts, each answers as a daemon with nothing behind it.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use async_trait::async_trait;
use ghost_api::models::{OutcomeVia, SessionOrigin, TurnRole, TurnVia};
use ghost_api::thread_link::{
    LOCAL_ENVIRONMENT_ID, ThreadChoiceView, ThreadLinkChoicesView, ThreadLinkProjectSelector,
    ThreadLinkSelectRequest, ThreadLinkState, ThreadLinkTarget, ThreadLinkUnlinkView,
    ThreadLinkView, sanitize_timestamp, sanitize_title,
};
use ghost_api::{
    ApiError, ApiResult, Controller, Phase, PhoneConnection, PhonePairing, PhoneView, Refusal,
    outcome_view,
};
use ghost_core::conversations::GHOST;
use ghost_core::models::Outcome;
use ghost_core::policy::{AutonomyPolicy, PolicyError};
use ghost_core::routes::{RouteName, RoutePolicy};
use ghost_infer::wake::parse_phrases;
use tracing::{info, warn};

use crate::config::GhostdSettings;
use crate::daemon::{Daemon, lock};
use crate::phone;
use crate::t3::{
    CliConfig, LinkHealth, LinkStore, ProjectSelector, T3Error, T3Transport, ThreadLink,
};

/// The phone listener's refusal, as the control API says it.
pub fn api_refusal(r: phone::Refusal) -> Refusal {
    match r {
        phone::Refusal::Busy => Refusal::Busy,
        phone::Refusal::NotReady => Refusal::NotReady,
        phone::Refusal::NoSuchLine => Refusal::NoSuchLine,
    }
}

#[async_trait]
impl Controller for Daemon {
    fn model_loads(&self) -> Vec<ghost_core::memory::Load> {
        self.late
            .models
            .get()
            .map(|m| m.loads.clone())
            .unwrap_or_default()
    }

    async fn microphone(&self) -> Option<ghost_api::models::MicrophoneView> {
        Some(self.mic_view())
    }

    async fn repair_microphone(&self) -> Result<String, String> {
        self.repair_mic(true).await
    }

    async fn reopen_microphone(&self) {
        // An automatic repair's rule: restart a running canceller at most, never install.
        if let Err(e) = self.repair_mic(false).await {
            tracing::info!("microphone: not reopened now: {e}");
        }
    }

    /// `conversation`: the line the session opens in (the desktop's Call button); Ghost
    /// when unset. A retired or unknown line is refused.
    async fn wake(&self, first_utterance: Option<String>, conversation: Option<String>) -> bool {
        if self.state.phase() != Phase::Passive {
            return false;
        }
        if first_utterance.is_none() && self.mic.is_off() {
            return false; // ADR 0057: a voice session would open the microphone
        }
        let Some(manual) = lock(&self.manual).clone() else {
            return false;
        };
        if !self.phone_q_empty() {
            return false; // a phone session is about to start
        }
        if let Some(slug) = conversation.as_deref().filter(|c| *c != GHOST) {
            let target = self
                .conversations()
                .and_then(|c| c.get(slug).ok().flatten());
            match target {
                Some(p) if !p.retired() => {}
                _ => return false,
            }
        }
        *lock(&self.start_in) = conversation.unwrap_or_else(|| GHOST.to_string());
        manual.trigger(first_utterance);
        true
    }

    async fn sleep(&self) -> bool {
        let Some(session) = self.session() else {
            return false;
        };
        // Said, so an end nobody asked Ghost for by voice is not taken for a hang-up
        // (2026-11-12: a session ended this way after a barge-in looked like one).
        info!("session: ended from the control API");
        self.state.set_ending();
        session.end().await;
        true
    }

    async fn set_listening(
        &self,
        listening: bool,
        minutes: Option<u32>,
    ) -> Result<Option<ghost_api::models::NotListening>, String> {
        Daemon::set_listening(self, listening, minutes).await
    }

    async fn say(&self, text: String, conversation: Option<String>) -> bool {
        if self.state.phase() == Phase::Starting {
            return false;
        }
        let Some(session) = self.session() else {
            *lock(&self.first_via) = TurnVia::Text;
            return self.wake(Some(text), conversation).await;
        };
        self.state.add_turn(TurnRole::User, &text, TurnVia::Text);
        let heard = lock(&self.heard).clone();
        if let Some(heard) = heard {
            heard("user", text.clone()).await;
        }
        session.say_text(&text).await;
        true
    }

    async fn confirm_pending(&self) -> Option<Outcome> {
        let gate = self.gate()?;
        let session = self.session()?;
        let session_id = self.state.session_id()?;
        let outcome = gate
            .confirm_pending(&session_id, "ui", None)
            .await
            .ok()
            .flatten()?;
        self.state.set_pending(None);
        self.state.outcome(outcome_view(&outcome), OutcomeVia::Ui);
        session
            .system_note(&format!(
                "[system] The operator confirmed from the desktop app. Verified result: {} \
                 Say what happened in a few words.",
                outcome.summary()
            ))
            .await;
        Some(outcome)
    }

    async fn cancel_pending(&self) -> bool {
        let (Some(gate), Some(session_id)) = (self.gate(), self.state.session_id()) else {
            return false;
        };
        if gate
            .cancel(&session_id, "cancelled from the desktop app")
            .ok()
            .flatten()
            .is_none()
        {
            return false;
        }
        self.state.set_pending(None);
        if let Some(session) = self.session() {
            session
                .system_note(
                    "[system] The operator cancelled the pending change from the desktop app. \
                     Nothing was changed. Acknowledge briefly.",
                )
                .await;
        }
        true
    }

    /// A Confirm on a change on the waiting list (ADR 0030). When it is the one the live
    /// session is waiting on, the session hears the result too.
    async fn confirm_proposal(&self, proposal_id: &str) -> Option<Outcome> {
        let gate = self.gate()?;
        let live = self
            .state
            .session_id()
            .and_then(|id| gate.pending(&id, None).ok().flatten());
        let outcome = gate
            .confirm_id(proposal_id, "ui", None)
            .await
            .ok()
            .flatten()?;
        self.state.outcome(outcome_view(&outcome), OutcomeVia::Ui);
        if live.is_some_and(|p| p.id == proposal_id) {
            self.state.set_pending(None);
            if let Some(session) = self.session() {
                session
                    .system_note(&format!(
                        "[system] The operator confirmed from the desktop app. Verified result: \
                         {} Say what happened in a few words.",
                        outcome.summary()
                    ))
                    .await;
            }
        }
        self.refresh_waiting_now();
        Some(outcome)
    }

    async fn cancel_proposal(&self, proposal_id: &str) -> bool {
        let Some(gate) = self.gate() else {
            return false;
        };
        let live = self
            .state
            .session_id()
            .and_then(|id| gate.pending(&id, None).ok().flatten());
        if gate
            .cancel_id(proposal_id, "cancelled from the waiting list")
            .ok()
            .flatten()
            .is_none()
        {
            return false;
        }
        if live.is_some_and(|p| p.id == proposal_id) {
            self.state.set_pending(None);
        }
        self.refresh_waiting_now();
        true
    }

    /// The file, and Ghost's folder with it (ADR 0035): watches.json and hooks.json
    /// edited by hand apply too.
    fn reload_policy(&self) -> Result<AutonomyPolicy, PolicyError> {
        let cfg = self.cfg();
        let policy = AutonomyPolicy::load_runtime(&cfg.policy_path)?;
        if let Some(gate) = self.gate() {
            gate.set_autonomy(policy.clone());
        }
        if let Some(routes) = self.routes() {
            match RoutePolicy::parse(policy.routes.as_ref(), &policy.source) {
                Ok(p) => routes.set_policy(p),
                Err(e) => warn!("routes: {e}"),
            }
        }
        if let Some(folder) = self.late.folder.get() {
            lock(folder).refresh(); // the watches and hooks follow
        }
        info!("policy reloaded from {}", policy.source);
        Ok(policy)
    }

    /// Apply what can change without a restart; return those keys. The wake phrases
    /// and the near-miss threshold are picked up by rebuilding the passive listener; the
    /// crossing-streams toggles (ADR 0019) by the next session, which reads them; the
    /// model connection (ADR 0037) by the next session and the next model step.
    fn apply_settings(&self, values: &BTreeMap<String, Option<String>>) -> Vec<String> {
        let mut applied = self.apply_model(values);
        applied.extend(Daemon::apply_realtime(self, values));
        let Some(listener) = lock(&self.listener).clone() else {
            return applied;
        };
        let mut wake = Vec::new();
        if let Some(v) = values.get("GHOST_WAKE_PHRASES") {
            let spec = v.clone().unwrap_or_default();
            let phrases = parse_phrases(Some(&spec));
            lock(&self.cfg).wake_phrases = spec;
            info!(
                "wake phrases: {}",
                phrases
                    .iter()
                    .map(|p| format!("{p:?}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            listener.set_phrases(phrases, None);
            wake.push("GHOST_WAKE_PHRASES".to_string());
        }
        if let Some(v) = values.get("GHOST_WAKE_FUZZY") {
            let fuzzy = match v.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                None => Some(GhostdSettings::default().wake_fuzzy),
                Some(s) => s.parse::<f64>().ok(),
            };
            if let Some(fuzzy) = fuzzy {
                lock(&self.cfg).wake_fuzzy = fuzzy;
                listener.set_phrases(listener.phrases(), Some(fuzzy));
                info!("wake fuzzy threshold: {fuzzy}");
                wake.push("GHOST_WAKE_FUZZY".to_string());
            }
        }
        if !wake.is_empty() {
            self.rearm.set();
        }
        applied.extend(wake);
        applied
    }

    fn apply_model(&self, values: &BTreeMap<String, Option<String>>) -> Vec<String> {
        Daemon::apply_model(self, values)
    }

    async fn check_realtime(&self) -> Option<ghost_api::realtime::RealtimeCheckView> {
        let settings = self.realtime_settings();
        let env = self.env();
        let at = chrono::Utc::now();
        let view = match ghost_voice::realtime::provider(&settings, |k| env.get(k).cloned()) {
            Err(e) => ghost_api::realtime::RealtimeCheckView {
                checked_at: at,
                provider: settings.provider.clone(),
                model: settings.model.clone(),
                reachable: false,
                error: Some(e),
                connect_ms: None,
                first_audio_ms: None,
                tools: None,
                usd: 0.0,
            },
            Ok(p) => {
                if let Some(vault) = self.passwords() {
                    vault.note_used(&[settings.password.as_str()]);
                }
                let r = ghost_voice::realtime::check::check(&*p).await;
                if r.usd > 0.0 {
                    self.realtime_ledger()
                        .add(&ghost_voice::realtime::spend::today(), r.usd);
                }
                info!(
                    "voice: realtime check: {} {} reachable={} first audio {:?} ms, consult {:?}",
                    r.provider, r.model, r.reachable, r.first_audio_ms, r.tools
                );
                ghost_api::realtime::RealtimeCheckView {
                    checked_at: at,
                    provider: r.provider,
                    model: r.model,
                    reachable: r.reachable,
                    error: r.error,
                    connect_ms: r.connect_ms,
                    first_audio_ms: r.first_audio_ms,
                    tools: r.tools,
                    usd: r.usd,
                }
            }
        };
        *lock(&self.realtime_check) = Some(view.clone());
        Some(view)
    }

    fn last_realtime_check(&self) -> Option<ghost_api::realtime::RealtimeCheckView> {
        lock(&self.realtime_check).clone()
    }

    fn realtime_spend(&self) -> Option<ghost_core::realtime::Spend> {
        Some(
            self.realtime_ledger()
                .read(&ghost_voice::realtime::spend::today()),
        )
    }

    async fn check_model(
        &self,
        env: ghost_api::controller::ModelEnv,
    ) -> Option<ghost_api::ModelCheckRun> {
        Some(Daemon::check_model(self, env).await)
    }

    fn last_model_check(&self) -> Option<ghost_api::ModelCheckRun> {
        Daemon::last_model_check(self)
    }

    fn routes_available(&self) -> Vec<RouteName> {
        Daemon::routes_available(self)
    }

    // --- conversations (ADR 0014) ----------------------------------------------------

    /// A click in the desktop app: the same transfer the model performs, fed in at the
    /// pipeline source so the announce, tone, voice and context frames arrive in order.
    async fn switch_conversation(&self, slug: &str) -> bool {
        let Some(session) = self.session() else {
            return false;
        };
        let Some(runtime) = &session.conversation else {
            return false;
        };
        if !runtime.switch_allowed() {
            return false;
        }
        session.switch(slug).await
    }

    async fn compact_conversation(&self, slug: &str) -> bool {
        let Some(session) = self.session() else {
            return false;
        };
        let Some(runtime) = &session.conversation else {
            return false;
        };
        if runtime.active().slug != slug {
            return false;
        }
        session
            .system_note(
                "[system] The operator asked, from the desktop app, to compact this \
                 conversation's memory now. Call change with conversations.compact and a \
                 fresh summary, then say in a few words that it is done.",
            )
            .await;
        true
    }

    fn voices(&self) -> Vec<String> {
        let Some(models) = self.models() else {
            return Vec::new();
        };
        let mut voices = models.voices.clone();
        voices.sort();
        voices
    }

    async fn sample_voice(&self, voice: &str, speed: f64, text: Option<String>) -> bool {
        let Some(models) = self.models() else {
            return false;
        };
        let line = text.unwrap_or_else(|| {
            let name = voice.split_once('_').map(|(_, n)| n).unwrap_or("");
            let mut chars = name.chars();
            let cap = match chars.next() {
                Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            };
            format!("Hi, this is {cap}. This is how I sound.")
        });
        let synth = models.tts.clone();
        let voice_id = voice.to_string();
        let rendered = tokio::task::spawn_blocking(move || {
            lock(&synth).synthesize(&line, &voice_id, speed as f32)
        })
        .await;
        let samples = match rendered {
            Ok(Ok(s)) => s,
            Ok(Err(e)) => {
                warn!("voice sample failed: {e}");
                return false;
            }
            Err(e) => {
                warn!("voice sample failed: {e}");
                return false;
            }
        };
        let device = self.voice().output_device.clone();
        if let Err(e) =
            (self.ports.play)(samples, ghost_voice::pipeline::TTS_SAMPLE_RATE, device).await
        {
            warn!("voice sample failed: {e}");
            return false;
        }
        true
    }

    // --- the phone (ADR 0016): the control API's side ---------------------------------

    fn phone_pairing(&self) -> Option<PhonePairing> {
        lock(&self.phone_listener).as_ref().map(|l| l.new_pairing())
    }

    fn phone_view(&self) -> PhoneView {
        match lock(&self.phone_listener).as_ref() {
            Some(l) => l.view(),
            None => PhoneView {
                address: None,
                addresses: Vec::new(),
                listen: Vec::new(),
                device: None,
            },
        }
    }

    async fn forget_phone(&self) -> bool {
        let listener = lock(&self.phone_listener).clone();
        match listener {
            Some(l) => l.forget().await,
            None => false,
        }
    }

    fn admit_phone(&self) -> Option<Refusal> {
        Daemon::admit_phone(self).map(api_refusal)
    }

    /// A phone's media, as a test hands one in: an `Arc<dyn ghost_rtc::Media>`.
    async fn start_phone(
        &self,
        connection: PhoneConnection,
        conversation: Option<String>,
    ) -> Option<Refusal> {
        let Ok(media) = connection.downcast::<Arc<dyn ghost_rtc::Media>>() else {
            return Some(Refusal::NotReady);
        };
        self.queue_phone(*media, conversation.as_deref())
            .map(api_refusal)
    }

    async fn end_phone(&self) -> bool {
        Daemon::end_phone(self).await
    }

    async fn passwords_opened(&self) {
        Daemon::passwords_opened(self).await;
    }

    fn outside_problem(&self) -> Option<String> {
        self.late.outside.get().and_then(|o| o.problem())
    }

    async fn thread_link(&self) -> ApiResult<ThreadLinkView> {
        let transport = self.t3_transport();
        thread_link_with(&transport).await
    }

    async fn thread_link_choices(
        &self,
        selector: ThreadLinkProjectSelector,
    ) -> ApiResult<ThreadLinkChoicesView> {
        let transport = self.t3_transport();
        thread_link_choices_with(&transport, selector).await
    }

    async fn set_thread_link(&self, req: ThreadLinkSelectRequest) -> ApiResult<ThreadLinkView> {
        let transport = self.t3_transport();
        set_thread_link_with(&transport, req).await
    }

    async fn clear_thread_link(&self) -> ApiResult<ThreadLinkUnlinkView> {
        let transport = self.t3_transport();
        clear_thread_link_with(&transport)
    }
}

fn target_view(link: &ThreadLink) -> ThreadLinkTarget {
    ThreadLinkTarget {
        environment_id: link.environment_id.clone(),
        project_id: link.project_id.clone(),
        thread_id: link.thread_id.clone(),
        linked_at: link.linked_at,
    }
}

async fn thread_link_with(transport: &T3Transport) -> ApiResult<ThreadLinkView> {
    let stored = match transport.current_link() {
        Ok(Some(link)) => link,
        Ok(None) => return Ok(ThreadLinkView::unlinked()),
        Err(T3Error::InvalidLinkState { .. }) => {
            // Never clear a broken link automatically.
            return Ok(ThreadLinkView {
                state: ThreadLinkState::Broken,
                verified: false,
                link: None,
                title: None,
                problem: Some("The saved thread link file is invalid.".to_string()),
            });
        }
        Err(T3Error::LinkStoreIo(_)) => {
            return Err(ApiError::internal("failed to read thread link store"));
        }
        Err(_) => {
            return Err(ApiError::internal("failed to read thread link"));
        }
    };

    // Request zero messages: UI only verifies the destination and reads its safe title.
    match transport.inspect_linked(0).await {
        Ok(inspection) => {
            let title = sanitize_title(&inspection.snapshot.thread.title);
            let link = Some(target_view(&inspection.link));
            let (state, problem) = match inspection.health {
                LinkHealth::Ready => (ThreadLinkState::Ready, None),
                LinkHealth::ReadOnly => (
                    ThreadLinkState::ReadOnly,
                    Some("The linked thread is read-only and cannot accept commands.".to_string()),
                ),
                LinkHealth::Archived => (
                    ThreadLinkState::Archived,
                    Some("The linked thread is archived and cannot accept commands.".to_string()),
                ),
            };
            Ok(ThreadLinkView {
                state,
                verified: true,
                link,
                title,
                problem,
            })
        }
        Err(T3Error::NoLinkedThread) => Ok(ThreadLinkView::unlinked()),
        Err(err) => {
            // Never clear a broken or unreachable link on GET.
            let (state, problem) = match err {
                T3Error::ThreadNotFound { .. } => (
                    ThreadLinkState::Broken,
                    "The linked thread was not found in T3 Code.",
                ),
                T3Error::LinkProjectMismatch { .. } => (
                    ThreadLinkState::Broken,
                    "The linked thread no longer belongs to the linked project.",
                ),
                T3Error::EnvironmentMismatch { .. } => (
                    ThreadLinkState::Broken,
                    "The linked thread targets a different T3 environment.",
                ),
                T3Error::InvalidLinkState { .. } => {
                    (ThreadLinkState::Broken, "The saved thread link is invalid.")
                }
                T3Error::CliNotFound => (ThreadLinkState::Unreachable, "The t3 CLI was not found."),
                T3Error::ServerNotRunning => {
                    (ThreadLinkState::Unreachable, "T3 Code is not running.")
                }
                T3Error::ServerUnreachable => (
                    ThreadLinkState::Unreachable,
                    "T3 Code could not be reached.",
                ),
                T3Error::CliTimeout { .. } => (
                    ThreadLinkState::Unreachable,
                    "Timed out verifying the linked thread in T3 Code.",
                ),
                _ => (
                    ThreadLinkState::Unreachable,
                    "Could not verify the linked thread with T3 Code.",
                ),
            };
            Ok(ThreadLinkView {
                state,
                verified: false,
                link: Some(target_view(&stored)),
                title: None,
                problem: Some(problem.to_string()),
            })
        }
    }
}

async fn thread_link_choices_with(
    transport: &T3Transport,
    selector: ThreadLinkProjectSelector,
) -> ApiResult<ThreadLinkChoicesView> {
    let t3_selector = match &selector {
        ThreadLinkProjectSelector::Id(id) => ProjectSelector::Id(id.clone()),
        ThreadLinkProjectSelector::Path(path) => ProjectSelector::Path(path.clone()),
    };

    let threads = transport
        .list_threads(&t3_selector)
        .await
        .map_err(map_choices_error)?;

    let current = transport.current_link().ok().flatten();
    let env_id = transport.config().environment_id.clone();
    let project_id = threads
        .first()
        .map(|t| t.project_id.clone())
        .or(match selector {
            ThreadLinkProjectSelector::Id(id) => Some(id),
            ThreadLinkProjectSelector::Path(_) => None,
        });

    let choices = threads
        .into_iter()
        .map(|t| {
            let linked = current.as_ref().is_some_and(|c| {
                c.environment_id == env_id
                    && c.project_id == t.project_id
                    && c.thread_id == t.thread_id
            });
            ThreadChoiceView {
                environment_id: env_id.clone(),
                project_id: t.project_id,
                thread_id: t.thread_id,
                title: sanitize_title(&t.title),
                status: t.status.to_string(),
                read_only: t.read_only,
                linked,
                updated_at: sanitize_timestamp(&t.updated_at),
            }
        })
        .collect();

    Ok(ThreadLinkChoicesView {
        environment_id: env_id,
        project_id,
        choices,
    })
}

async fn set_thread_link_with(
    transport: &T3Transport,
    req: ThreadLinkSelectRequest,
) -> ApiResult<ThreadLinkView> {
    let environment_id = req
        .environment_id
        .unwrap_or_else(|| LOCAL_ENVIRONMENT_ID.to_string());
    let target = ThreadLink::new(environment_id, req.project_id, req.thread_id)
        .map_err(map_set_link_error)?;

    let inspection = transport
        .link_thread(target)
        .await
        .map_err(map_set_link_error)?;

    Ok(ThreadLinkView {
        state: ThreadLinkState::Ready,
        verified: true,
        link: Some(target_view(&inspection.link)),
        title: sanitize_title(&inspection.snapshot.thread.title),
        problem: None,
    })
}

fn clear_thread_link_with(transport: &T3Transport) -> ApiResult<ThreadLinkUnlinkView> {
    let removed = transport.unlink().map_err(|err| match err {
        T3Error::InvalidLinkState { .. } => {
            ApiError::conflict("Refused to remove an invalid thread link path.")
        }
        _ => ApiError::internal("Failed to remove thread link."),
    })?;
    Ok(ThreadLinkUnlinkView { removed })
}

fn map_choices_error(err: T3Error) -> ApiError {
    match err {
        T3Error::InvalidIdentifier { reason, .. } => {
            ApiError::invalid(&["body", "project_id"], reason, "value_error")
        }
        T3Error::InvalidProjectSelector { reason } => {
            ApiError::invalid(&["body", "project_path"], reason, "value_error")
        }
        T3Error::ProjectNotFound => ApiError::not_found("T3 project not found."),
        T3Error::CliNotFound => ApiError::unavailable("The t3 CLI was not found."),
        T3Error::ServerNotRunning => ApiError::unavailable("T3 Code is not running."),
        T3Error::ServerUnreachable => ApiError::unavailable("T3 Code could not be reached."),
        T3Error::CliTimeout { .. } => {
            ApiError::unavailable("Timed out listing threads from T3 Code.")
        }
        T3Error::ServerToolMissing { .. }
        | T3Error::UnsupportedCliSubcommand { .. }
        | T3Error::CliOutputLimitExceeded { .. }
        | T3Error::CliFailed { .. }
        | T3Error::ProtocolError { .. }
        | T3Error::ProcessIo(_) => ApiError::unavailable("Could not list threads from T3 Code."),
        _ => ApiError::internal("Failed to list threads from T3 Code."),
    }
}

fn map_set_link_error(err: T3Error) -> ApiError {
    match err {
        T3Error::InvalidIdentifier { kind, reason } => {
            ApiError::invalid(&["body", kind], reason, "value_error")
        }
        T3Error::EnvironmentMismatch { .. } => {
            ApiError::unprocessable("That T3 environment is not supported by this daemon.")
        }
        T3Error::ThreadNotFound { .. } => ApiError::not_found("That T3 thread was not found."),
        T3Error::LinkProjectMismatch { .. } => {
            ApiError::conflict("That thread belongs to a different T3 project.")
        }
        T3Error::ThreadReadOnly { .. } => {
            ApiError::conflict("That thread is read-only and cannot be linked.")
        }
        T3Error::ThreadArchived { .. } => {
            ApiError::conflict("That thread is archived and cannot be linked.")
        }
        T3Error::InvalidLinkState { .. } => {
            ApiError::conflict("Refused to overwrite an invalid thread link path.")
        }
        T3Error::LinkStoreIo(_) => ApiError::internal("Failed to save thread link."),
        T3Error::CliNotFound => ApiError::unavailable("The t3 CLI was not found."),
        T3Error::ServerNotRunning => ApiError::unavailable("T3 Code is not running."),
        T3Error::ServerUnreachable => ApiError::unavailable("T3 Code could not be reached."),
        T3Error::CliTimeout { .. } => {
            ApiError::unavailable("Timed out verifying that thread in T3 Code.")
        }
        T3Error::ServerToolMissing { .. }
        | T3Error::UnsupportedCliSubcommand { .. }
        | T3Error::CliOutputLimitExceeded { .. }
        | T3Error::CliFailed { .. }
        | T3Error::ProtocolError { .. }
        | T3Error::ProcessIo(_) => {
            ApiError::unavailable("Could not verify that thread with T3 Code.")
        }
        _ => ApiError::internal("Failed to link thread."),
    }
}

impl Daemon {
    fn t3_transport(&self) -> T3Transport {
        T3Transport::new(
            CliConfig::default(),
            LinkStore::in_dir(&self.cfg().data_dir),
        )
    }
}

impl Daemon {
    /// Whether a phone session may start now (the listener's cheap check).
    pub fn admit_phone(&self) -> Option<phone::Refusal> {
        if self.state.phase() == Phase::Starting || !self.state.models_ready() {
            return Some(phone::Refusal::NotReady);
        }
        if !self.waiting_flag.load(Ordering::SeqCst)
            || self.session().is_some()
            || self.state.phase() != Phase::Passive
            || !self.phone_q_empty()
        {
            return Some(phone::Refusal::Busy);
        }
        None
    }

    /// Hand an accepted peer to the passive loop, in `conversation` or in Ghost.
    pub fn queue_phone(
        &self,
        media: Arc<dyn ghost_rtc::Media>,
        conversation: Option<&str>,
    ) -> Option<phone::Refusal> {
        self.queue_phone_for(media, conversation, None)
    }

    /// The same, for a call the phone made because Ghost rang it about `item` (ADR 0051):
    /// the session opens with it.
    pub fn queue_phone_for(
        &self,
        media: Arc<dyn ghost_rtc::Media>,
        conversation: Option<&str>,
        item: Option<&str>,
    ) -> Option<phone::Refusal> {
        let line = conversation.unwrap_or(GHOST).to_string();
        if line != GHOST {
            let profile = self
                .conversations()
                .and_then(|c| c.get(&line).ok().flatten());
            match profile {
                Some(p) if !p.retired() => {}
                _ => return Some(phone::Refusal::NoSuchLine),
            }
        }
        if let Some(r) = self.admit_phone() {
            return Some(r);
        }
        self.phone_end.clear();
        let mut pending = crate::session::pending_phone(media, &line);
        pending.item = item.map(String::from);
        self.put_phone(pending);
        None
    }

    /// End the phone's session if one is running (or is about to).
    pub async fn end_phone(&self) -> bool {
        if *lock(&self.origin) == Some(SessionOrigin::Phone) || !self.phone_q_empty() {
            self.phone_end.set();
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    //! `test_desk_voice.py`'s typed reply, and `test_phone.py`'s daemon tests, by name.

    use std::sync::Mutex;

    use ghost_api::models::Phase;

    use super::*;
    use crate::daemon::tests::daemon;
    use crate::phone_host::tests::FakeMedia;

    #[tokio::test]
    async fn test_a_typed_reply_answers_the_session_like_a_spoken_one() {
        // The desktop's chat input is a reply too: it reaches the digest and desk voice.
        // Without a session a typed line is the wake with those words, as the first turn.
        let tmp = tempfile::tempdir().unwrap();
        let d = daemon(tmp.path());
        let heard: Arc<Mutex<Vec<(String, String)>>> = Arc::new(Mutex::new(Vec::new()));
        *lock(&d.heard) = Some({
            let heard = heard.clone();
            Arc::new(move |role: &'static str, text: String| {
                let heard = heard.clone();
                Box::pin(async move {
                    heard.lock().unwrap().push((role.to_string(), text));
                })
            })
        });
        // no session yet: starting refuses, passive wakes with the words
        assert!(!d.say("yeah, go on".into(), None).await);
        let manual = crate::wake::FileWakeDetector::new(tmp.path().join("rt/wake"));
        manual.arm();
        *lock(&d.manual) = Some(manual.clone());
        d.state.set_phase(Phase::Passive, None, None);
        let waiting = {
            let m = manual.clone();
            tokio::spawn(async move { m.wait().await })
        };
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        assert!(d.say("yeah, go on".into(), None).await);
        assert_eq!(waiting.await.unwrap(), Some("yeah, go on".into()));
        assert_eq!(*lock(&d.first_via), TurnVia::Text);
        assert!(heard.lock().unwrap().is_empty()); // the session's turn handler hears it later
    }

    #[tokio::test]
    async fn test_daemon_admits_a_phone_only_while_passive() {
        let tmp = tempfile::tempdir().unwrap();
        let d = daemon(tmp.path());
        assert_eq!(d.admit_phone(), Some(phone::Refusal::NotReady)); // starting, models loading
        d.state.set_models_ready(true);
        d.state.set_phase(Phase::Passive, None, None);
        assert_eq!(d.admit_phone(), Some(phone::Refusal::Busy)); // the loop isn't waiting yet
        d.waiting_flag.store(true, Ordering::SeqCst);
        assert_eq!(d.admit_phone(), None);

        let conn: Arc<dyn ghost_rtc::Media> = Arc::new(FakeMedia::default());
        assert_eq!(d.queue_phone(conn.clone(), None), None);
        assert_eq!(d.admit_phone(), Some(phone::Refusal::Busy)); // one phone at a time
        let another: Arc<dyn ghost_rtc::Media> = Arc::new(FakeMedia::default());
        assert_eq!(d.queue_phone(another, None), Some(phone::Refusal::Busy));
        assert!(!d.wake(None, None).await); // the desk can't take it now
        assert!(Daemon::end_phone(&d).await && d.phone_end.is_set());
        let pending = d.take_phone().unwrap();
        assert_eq!(pending.line, "ghost"); // Ghost when the offer names no line
        assert!(std::ptr::addr_eq(
            Arc::as_ptr(&pending.media),
            Arc::as_ptr(&conn)
        ));
        let another: Arc<dyn ghost_rtc::Media> = Arc::new(FakeMedia::default());
        assert_eq!(
            d.queue_phone(another, Some("no-such-thread")),
            Some(phone::Refusal::NoSuchLine)
        );
        // Never during a desk session, and /end never ends one.
        let tmp = tempfile::tempdir().unwrap();
        let d = daemon(tmp.path());
        d.state.set_models_ready(true);
        d.waiting_flag.store(true, Ordering::SeqCst);
        d.state
            .set_phase(Phase::Listening, Some("s1"), Some(SessionOrigin::Desk));
        assert_eq!(d.admit_phone(), Some(phone::Refusal::Busy));
        assert_eq!(d.state.session_origin(), Some(SessionOrigin::Desk));
        assert!(!Daemon::end_phone(&d).await); // /end never ends a desk session
    }

    #[tokio::test]
    async fn the_controller_answers_before_run_as_a_daemon_with_nothing_behind_it() {
        let tmp = tempfile::tempdir().unwrap();
        let d = daemon(tmp.path());
        assert!(!d.sleep().await);
        assert!(d.confirm_pending().await.is_none());
        assert!(!d.cancel_pending().await);
        assert!(d.confirm_proposal("p1").await.is_none());
        assert!(!d.cancel_proposal("p1").await);
        assert!(!d.switch_conversation("legal").await);
        assert!(!d.compact_conversation("ghost").await);
        assert!(d.voices().is_empty());
        assert!(!d.sample_voice("af_heart", 1.0, None).await);
        assert_eq!(d.routes_available(), vec![RouteName::Digest]);
        assert!(d.apply_settings(&BTreeMap::new()).is_empty());
        // With the phone listener off, nothing to pair, show or forget.
        let tmp = tempfile::tempdir().unwrap();
        let d = daemon(tmp.path());
        assert!(d.phone_pairing().is_none());
        assert!(d.phone_view().address.is_none());
        assert!(!d.forget_phone().await);
    }

    use std::collections::VecDeque;
    use std::path::PathBuf;

    use crate::t3::{CliOutput, CliRequest, T3Cli};

    struct ScriptedCli {
        recorded: Mutex<Vec<Vec<String>>>,
        responses: Mutex<VecDeque<Result<CliOutput, T3Error>>>,
    }

    impl ScriptedCli {
        fn new(responses: Vec<Result<CliOutput, T3Error>>) -> Self {
            Self {
                recorded: Mutex::new(Vec::new()),
                responses: Mutex::new(responses.into()),
            }
        }

        fn calls(&self) -> Vec<Vec<String>> {
            self.recorded.lock().unwrap().clone()
        }
    }

    #[async_trait]
    impl T3Cli for ScriptedCli {
        async fn run(
            &self,
            _config: &CliConfig,
            request: CliRequest,
        ) -> Result<CliOutput, T3Error> {
            assert!(
                !request.args.iter().any(|a| a == "send"),
                "thread-link UI control API must never invoke `t3 thread send`"
            );
            assert!(
                request.stdin.is_none(),
                "thread-link UI control API must never pipe stdin messages"
            );
            self.recorded.lock().unwrap().push(request.args);
            self.responses
                .lock()
                .unwrap()
                .pop_front()
                .expect("unexpected extra CLI invocation in test")
        }
    }

    fn ok_json(value: serde_json::Value) -> Result<CliOutput, T3Error> {
        Ok(CliOutput {
            exit_code: Some(0),
            stdout: serde_json::to_vec(&value).unwrap(),
            stderr: Vec::new(),
        })
    }

    fn thread_show_json(
        project_id: &str,
        thread_id: &str,
        title: &str,
        read_only: bool,
        archived: bool,
    ) -> serde_json::Value {
        serde_json::json!({
            "thread": {
                "threadId": thread_id,
                "projectId": project_id,
                "title": title,
                "status": "idle",
                "readOnly": read_only,
                "archived": archived,
                "createdAt": "2026-12-14T19:00:00Z",
                "updatedAt": "2026-12-14T20:00:00Z"
            },
            "messages": [
                {
                    "role": "assistant",
                    "runId": "run-1",
                    "text": "PRIVATE-MESSAGE-MUST-NEVER-LEAK"
                }
            ],
            "error": null
        })
    }

    #[tokio::test]
    async fn thread_link_unlinked_and_delete_never_invoke_t3() {
        let tmp = tempfile::tempdir().unwrap();
        let cli = Arc::new(ScriptedCli::new(vec![]));
        let transport = T3Transport::with_cli(
            CliConfig::default(),
            LinkStore::in_dir(tmp.path()),
            cli.clone(),
        );

        let view = thread_link_with(&transport).await.unwrap();
        assert_eq!(view, ThreadLinkView::unlinked());

        let cleared = clear_thread_link_with(&transport).unwrap();
        assert!(!cleared.removed);
        assert!(cli.calls().is_empty());
    }

    #[tokio::test]
    async fn thread_link_put_get_choices_and_delete_round_trip() {
        let tmp = tempfile::tempdir().unwrap();
        let secret_title = "Voice\n\x1b[31mRefactor\x1b[0m Thread";
        let cli = Arc::new(ScriptedCli::new(vec![
            // 1. PUT /thread-link -> link_thread -> thread show
            ok_json(thread_show_json(
                "proj-ghost",
                "thr-1",
                secret_title,
                false,
                false,
            )),
            // 2. GET /thread-link -> inspect_linked(0) -> thread show --messages 0
            ok_json(thread_show_json(
                "proj-ghost",
                "thr-1",
                secret_title,
                false,
                false,
            )),
            // 3. POST /thread-link/choices (by explicit path) -> thread list
            ok_json(serde_json::json!([
                {
                    "threadId": "thr-1",
                    "projectId": "proj-ghost",
                    "title": secret_title,
                    "status": "idle",
                    "readOnly": false,
                    "updatedAt": "2026-12-14T20:00:00Z"
                },
                {
                    "threadId": "thr-sub",
                    "projectId": "proj-ghost",
                    "title": "Subagent helper",
                    "status": "running",
                    "relationshipToParent": "subagent",
                    "readOnly": true,
                    "updatedAt": "2026-12-14T20:01:00Z"
                },
                {
                    "threadId": "thr-2",
                    "projectId": "proj-ghost",
                    "title": "Docs\tcleanup",
                    "status": "completed",
                    "readOnly": false,
                    "updatedAt": "2026-12-14T19:50:00Z"
                }
            ])),
        ]));
        let store = LinkStore::in_dir(tmp.path());
        let transport = T3Transport::with_cli(CliConfig::default(), store.clone(), cli.clone());

        // PUT verifies via link_thread and persists opaque IDs only (no title, no messages).
        let linked = set_thread_link_with(
            &transport,
            ThreadLinkSelectRequest {
                environment_id: None,
                project_id: "proj-ghost".into(),
                thread_id: "thr-1".into(),
            },
        )
        .await
        .unwrap();
        assert_eq!(linked.state, ThreadLinkState::Ready);
        assert!(linked.verified);
        assert_eq!(linked.title.as_deref(), Some("Voice Refactor Thread"));
        assert!(linked.problem.is_none());

        let on_disk = std::fs::read_to_string(store.path()).unwrap();
        assert!(!on_disk.contains("Voice"));
        assert!(!on_disk.contains("Refactor"));
        assert!(!on_disk.contains("PRIVATE-MESSAGE"));
        assert!(on_disk.contains("proj-ghost"));
        assert!(on_disk.contains("thr-1"));

        // GET verifies with --messages 0 and returns stored destination + safe title.
        let got = thread_link_with(&transport).await.unwrap();
        assert_eq!(got.state, ThreadLinkState::Ready);
        assert!(got.verified);
        assert_eq!(got.title.as_deref(), Some("Voice Refactor Thread"));
        assert_eq!(got.link.as_ref().unwrap().thread_id, "thr-1");

        // POST /thread-link/choices uses explicit project path, drops subagents, marks linked.
        let choices = thread_link_choices_with(
            &transport,
            ThreadLinkProjectSelector::Path(PathBuf::from("/workspace/ghost")),
        )
        .await
        .unwrap();
        assert_eq!(choices.environment_id, "local");
        assert_eq!(choices.project_id.as_deref(), Some("proj-ghost"));
        assert_eq!(choices.choices.len(), 2);
        assert_eq!(choices.choices[0].thread_id, "thr-1");
        assert!(choices.choices[0].linked);
        assert_eq!(
            choices.choices[0].title.as_deref(),
            Some("Voice Refactor Thread")
        );
        assert_eq!(choices.choices[1].thread_id, "thr-2");
        assert!(!choices.choices[1].linked);
        assert_eq!(choices.choices[1].title.as_deref(), Some("Docs cleanup"));

        let calls = cli.calls();
        assert_eq!(calls.len(), 3);
        // Neither linking nor checking the destination requests message bodies.
        assert_eq!(calls[0], calls[1]);
        assert_eq!(
            calls[1],
            vec!["thread", "show", "--messages", "0", "--json", "thr-1"]
        );
        // Choices call passed explicit --project path.
        assert_eq!(
            calls[2],
            vec!["thread", "list", "--project", "/workspace/ghost", "--json"]
        );

        // DELETE unlinks explicitly without calling t3.
        let cleared = clear_thread_link_with(&transport).unwrap();
        assert!(cleared.removed);
        assert!(!store.path().exists());
        assert!(!clear_thread_link_with(&transport).unwrap().removed);
        assert_eq!(cli.calls().len(), 3);
    }

    #[tokio::test]
    async fn broken_or_unreachable_link_is_never_cleared_on_get_or_failed_put() {
        let tmp = tempfile::tempdir().unwrap();
        let store = LinkStore::in_dir(tmp.path());
        let saved = ThreadLink::local("proj-ghost", "thr-saved").unwrap();
        store.save(&saved).unwrap();

        let cli = Arc::new(ScriptedCli::new(vec![
            // 1. GET when thread is missing -> Broken, file kept
            Err(T3Error::ThreadNotFound {
                thread_id: "thr-saved".into(),
            }),
            // 2. GET when T3 server is not running -> Unreachable, file kept
            Err(T3Error::ServerNotRunning),
            // 3. GET when thread moved to another project -> Broken, file kept
            ok_json(thread_show_json(
                "proj-other",
                "thr-saved",
                "Moved thread",
                false,
                false,
            )),
            // 4. GET when thread is archived -> Archived (verified), file kept
            ok_json(thread_show_json(
                "proj-ghost",
                "thr-saved",
                "Old thread",
                false,
                true,
            )),
            // 5. PUT targeting a thread in a different project -> 409, old link kept
            ok_json(thread_show_json(
                "proj-other",
                "thr-new",
                "Other project",
                false,
                false,
            )),
            // 6. PUT targeting a read-only thread -> 409, old link kept
            ok_json(thread_show_json(
                "proj-ghost",
                "thr-ro",
                "Read-only",
                true,
                false,
            )),
        ]));
        let transport = T3Transport::with_cli(CliConfig::default(), store.clone(), cli);

        let missing = thread_link_with(&transport).await.unwrap();
        assert_eq!(missing.state, ThreadLinkState::Broken);
        assert!(!missing.verified);
        assert_eq!(missing.link.as_ref().unwrap().thread_id, "thr-saved");
        assert!(missing.title.is_none());
        assert!(missing.problem.is_some());
        assert_eq!(store.load().unwrap().unwrap().thread_id, "thr-saved");

        let unreachable = thread_link_with(&transport).await.unwrap();
        assert_eq!(unreachable.state, ThreadLinkState::Unreachable);
        assert!(!unreachable.verified);
        assert_eq!(unreachable.link.as_ref().unwrap().thread_id, "thr-saved");
        assert!(unreachable.title.is_none());
        assert_eq!(store.load().unwrap().unwrap().thread_id, "thr-saved");

        let mismatch = thread_link_with(&transport).await.unwrap();
        assert_eq!(mismatch.state, ThreadLinkState::Broken);
        assert!(!mismatch.verified);
        assert_eq!(store.load().unwrap().unwrap().thread_id, "thr-saved");

        let archived = thread_link_with(&transport).await.unwrap();
        assert_eq!(archived.state, ThreadLinkState::Archived);
        assert!(archived.verified);
        assert_eq!(archived.title.as_deref(), Some("Old thread"));
        assert_eq!(store.load().unwrap().unwrap().thread_id, "thr-saved");

        let err_mismatch = set_thread_link_with(
            &transport,
            ThreadLinkSelectRequest {
                environment_id: None,
                project_id: "proj-ghost".into(),
                thread_id: "thr-new".into(),
            },
        )
        .await
        .unwrap_err();
        assert_eq!(err_mismatch.status.as_u16(), 409);
        assert_eq!(store.load().unwrap().unwrap().thread_id, "thr-saved");

        let err_ro = set_thread_link_with(
            &transport,
            ThreadLinkSelectRequest {
                environment_id: None,
                project_id: "proj-ghost".into(),
                thread_id: "thr-ro".into(),
            },
        )
        .await
        .unwrap_err();
        assert_eq!(err_ro.status.as_u16(), 409);
        assert_eq!(store.load().unwrap().unwrap().thread_id, "thr-saved");

        // Wrong environment -> 422 before calling t3, old link kept.
        let err_env = set_thread_link_with(
            &transport,
            ThreadLinkSelectRequest {
                environment_id: Some("remote-env".into()),
                project_id: "proj-ghost".into(),
                thread_id: "thr-1".into(),
            },
        )
        .await
        .unwrap_err();
        assert_eq!(err_env.status.as_u16(), 422);
        assert_eq!(store.load().unwrap().unwrap().thread_id, "thr-saved");
    }

    #[tokio::test]
    async fn corrupt_link_file_reports_broken_without_clearing_and_choices_never_auto_links() {
        let tmp = tempfile::tempdir().unwrap();
        let store = LinkStore::in_dir(tmp.path());
        std::fs::write(store.path(), "{not valid json").unwrap();

        let cli = Arc::new(ScriptedCli::new(vec![
            Err(T3Error::ProjectNotFound),
            Err(T3Error::ServerNotRunning),
        ]));
        let transport = T3Transport::with_cli(CliConfig::default(), store.clone(), cli);

        let broken = thread_link_with(&transport).await.unwrap();
        assert_eq!(broken.state, ThreadLinkState::Broken);
        assert!(!broken.verified);
        assert!(broken.link.is_none());
        assert!(broken.problem.is_some());
        // Corrupt file still untouched on disk.
        assert_eq!(
            std::fs::read_to_string(store.path()).unwrap(),
            "{not valid json"
        );

        let not_found =
            thread_link_choices_with(&transport, ThreadLinkProjectSelector::Id("proj-404".into()))
                .await
                .unwrap_err();
        assert_eq!(not_found.status.as_u16(), 404);

        let unavail =
            thread_link_choices_with(&transport, ThreadLinkProjectSelector::Id("proj-1".into()))
                .await
                .unwrap_err();
        assert_eq!(unavail.status.as_u16(), 503);
    }
}
