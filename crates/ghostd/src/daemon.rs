//! The dictation daemon: owns the Unix socket control API, Parakeet + Silero models,
//! PipeWire audio devices, MPRIS media pause/resume, password vault, error reports,
//! GlobalShortcuts / RemoteDesktop portal dictation, and clean shutdown.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, RwLock, Weak};
use std::time::Duration;

use chrono::{DateTime, Utc};
use futures::future::BoxFuture;
use ghost_api::deps::{Deps, DevicesPort};
use ghost_api::models::{DebugAudioMark, DeviceInfo, NotListening, Phase};
use ghost_api::reports::{ReportTestView, ReportsPort, ReportsView};
use ghost_api::state::DaemonState;
use ghost_api::uninstall::UninstallPort;
use ghost_core::connection::{CLAUDE_CODE, Target};
use ghost_core::environment::{Inherited, SharedInherited};
use ghost_core::listening::{Listening, Mic};
use ghost_core::passwords::{Passwords, SharedEnviron};
use ghost_infer::Parakeet;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

use crate::config::Config;
use crate::controller::DaemonController;
use crate::dictation::desk::{
    DeskLive, KeyDesk, KeyPort, ModelReviewer, PausePlayers, PortalEscape, PortalTyper, SinkMute,
};
use crate::dictation::history::{HistoryPort, HistoryStore};
use crate::dictation::shell::{GnomeShellInput, ShellInput};
use crate::dictation::stt::{MediaIn, SharedRecognizer};
use crate::dictation::{DaemonHost, DesktopNotes, Dictation, DictationDesk, LIMIT, Parts};
use crate::microphone::{self, SoundFacts};
use crate::players::{MprisPlayers, PlayersPort};
use crate::speech_models::SpeechModelsDesk;

/// How long dictation waits for a prior capture to release the microphone.
pub const GRANT_WAIT: Duration = Duration::from_secs(3);

/// Lock a mutex, recovering from poison.
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Loaded local dictation models: Parakeet ASR + Silero VAD path.
pub struct DictationModels {
    pub stt: SharedRecognizer,
    pub silero: PathBuf,
}

pub type MediaFactory = Arc<dyn Fn() -> Result<Box<dyn MediaIn>, String> + Send + Sync>;
pub type PlaySound = Arc<
    dyn Fn(Vec<i16>, u32, Option<String>) -> BoxFuture<'static, Result<(), String>> + Send + Sync,
>;
pub type SoundFactsFn = Arc<dyn Fn() -> Option<SoundFacts> + Send + Sync>;
pub type LoadModelsFn = Arc<dyn Fn(&Config) -> Result<DictationModels, String> + Send + Sync>;

/// Injectable ports for testing without hardware or real ONNX files.
pub struct DaemonPorts {
    pub dictation_media: Option<MediaFactory>,
    pub play: PlaySound,
    pub sound_facts: SoundFactsFn,
    pub load_models: LoadModelsFn,
    pub players: Arc<dyn PlayersPort>,
    pub devices: Arc<dyn DevicesPort>,
    pub dictation_notes: Option<Arc<dyn crate::dictation::Notifier>>,
    pub dictation_shell: Option<Arc<dyn ShellInput>>,
}

impl Default for DaemonPorts {
    fn default() -> Self {
        Self {
            dictation_media: None,
            play: Arc::new(|samples, rate, device| {
                Box::pin(async move {
                    tokio::task::spawn_blocking(move || play_pcm(&samples, rate, device.as_deref()))
                        .await
                        .map_err(|e| e.to_string())?
                })
            }),
            sound_facts: Arc::new(microphone::live_facts),
            load_models: Arc::new(load_local_models),
            players: Arc::new(MprisPlayers::default()),
            devices: Arc::new(PipeWireDevices),
            dictation_notes: None,
            dictation_shell: None,
        }
    }
}

fn play_pcm(samples: &[i16], rate: u32, device: Option<&str>) -> Result<(), String> {
    if samples.is_empty() {
        return Ok(());
    }
    let cfg = ghost_audio::PlaybackConfig {
        name: "ghost-chime".into(),
        sink: device.map(String::from),
        rate,
        ..Default::default()
    };
    let mut pb = ghost_audio::Playback::open(cfg).map_err(|e| e.to_string())?;
    let rt = tokio::runtime::Handle::try_current();
    let samples = samples.to_vec();
    match rt {
        Ok(h) => h.block_on(async {
            pb.write(&samples).await.map_err(|e| e.to_string())?;
            let _ = pb.drain().await;
            Ok(())
        }),
        Err(_) => {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| e.to_string())?;
            rt.block_on(async {
                pb.write(&samples).await.map_err(|e| e.to_string())?;
                let _ = pb.drain().await;
                Ok(())
            })
        }
    }
}

fn load_local_models(cfg: &Config) -> Result<DictationModels, String> {
    let _ = ghost_infer::session::environment().map_err(|e| e.to_string())?;
    let silero = ghost_infer::models::resolve_for_process(ghost_infer::models::SILERO)
        .map_err(|e| e.to_string())?;
    let parakeet = Parakeet::load(&cfg.parakeet_paths(), 4).map_err(|e| e.to_string())?;
    Ok(DictationModels {
        stt: Arc::new(Mutex::new(parakeet)),
        silero,
    })
}

struct PipeWireDevices;

impl DevicesPort for PipeWireDevices {
    fn list(&self) -> (Vec<DeviceInfo>, Vec<DeviceInfo>) {
        let Some(facts) = microphone::live_facts() else {
            return (Vec::new(), Vec::new());
        };
        let mut inputs = Vec::new();
        let mut outputs = Vec::new();
        for (idx, n) in facts.nodes.iter().enumerate() {
            let id = idx as u32 + 1;
            if n.is_source() {
                inputs.push(DeviceInfo {
                    id,
                    name: n.name.clone(),
                    description: if n.description.is_empty() {
                        n.name.clone()
                    } else {
                        n.description.clone()
                    },
                    direction: "input".into(),
                    is_default: facts.default_source.as_deref() == Some(n.name.as_str()),
                });
            } else if n.is_sink() {
                outputs.push(DeviceInfo {
                    id,
                    name: n.name.clone(),
                    description: if n.description.is_empty() {
                        n.name.clone()
                    } else {
                        n.description.clone()
                    },
                    direction: "output".into(),
                    is_default: facts.default_sink.as_deref() == Some(n.name.as_str()),
                });
            }
        }
        (inputs, outputs)
    }
}

/// Build a `ghost_llm::claude_code::ClaudeCode` client when `target` uses the `claude-code`
/// provider.
pub fn claude_code_for(
    target: &Target,
    started_env: &HashMap<String, String>,
) -> Option<ghost_llm::claude_code::ClaudeCode> {
    if target.provider != CLAUDE_CODE {
        return None;
    }
    let binary =
        ghost_core::other_tools::which(ghost_core::other_tools::program::BINARY, started_env)?;
    let settings =
        ghost_llm::claude_code::Settings::new(binary, target.model.clone(), started_env.clone());
    Some(ghost_llm::claude_code::ClaudeCode::new(settings))
}

/// Convert [`Listening`] into the API's `Option<NotListening>`.
pub fn not_listening_view(l: Listening, now: DateTime<Utc>) -> Option<NotListening> {
    match l.at(now) {
        Listening::On => None,
        Listening::Off { until } => Some(NotListening { until }),
    }
}

/// The dictation daemon.
pub struct Daemon {
    cfg: RwLock<Config>,
    pub state: Arc<DaemonState>,
    pub mic: Arc<Mic>,
    pub captures: Arc<ghost_audio::live::Registry>,
    models: Mutex<Option<Arc<DictationModels>>>,
    models_wake: Arc<Notify>,
    dictation: OnceLock<Arc<Dictation>>,
    dictation_key: OnceLock<Arc<KeyDesk>>,
    dictation_history: OnceLock<Arc<HistoryStore>>,
    speech_models: OnceLock<Arc<SpeechModelsDesk>>,
    passwords: OnceLock<Arc<Passwords>>,
    reports: OnceLock<Arc<ghost_reports::Reporter>>,
    pub environ: SharedEnviron,
    pub started_env: Arc<HashMap<String, String>>,
    pub inherited: SharedInherited,
    pub stop: CancellationToken,
    pub ports: DaemonPorts,
}

impl Daemon {
    pub fn new(cfg: Config) -> Arc<Self> {
        let started_env: HashMap<String, String> = std::env::vars().collect();
        let file = ghost_core::envfile::read_env(&cfg.settings_path).unwrap_or_default();
        let inherited = Inherited::from_start(&started_env, &file);
        let build = crate::build_info::detect(None, None, Some(&started_env));
        let state = Arc::new(DaemonState::with_build(crate::build_info::version(), build));
        Self::with_parts(cfg, state, started_env, inherited, DaemonPorts::default())
    }

    pub fn with_parts(
        cfg: Config,
        state: Arc<DaemonState>,
        started_env: HashMap<String, String>,
        inherited: Inherited,
        ports: DaemonPorts,
    ) -> Arc<Self> {
        let mut live = HashMap::new();
        let file = ghost_core::envfile::read_env(&cfg.settings_path).unwrap_or_default();
        for (k, v) in file {
            live.insert(k, v);
        }
        Arc::new(Self {
            cfg: RwLock::new(cfg),
            state,
            mic: Arc::new(Mic::new()),
            captures: ghost_audio::live::Registry::new(),
            models: Mutex::new(None),
            models_wake: Arc::new(Notify::new()),
            dictation: OnceLock::new(),
            dictation_key: OnceLock::new(),
            dictation_history: OnceLock::new(),
            speech_models: OnceLock::new(),
            passwords: OnceLock::new(),
            reports: OnceLock::new(),
            environ: Arc::new(Mutex::new(live)),
            started_env: Arc::new(started_env),
            inherited: Arc::new(RwLock::new(inherited)),
            stop: CancellationToken::new(),
            ports,
        })
    }

    pub fn cfg(&self) -> Config {
        self.cfg.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn cfg_mut(&self) -> std::sync::RwLockWriteGuard<'_, Config> {
        self.cfg.write().unwrap_or_else(|e| e.into_inner())
    }

    pub fn env(&self) -> HashMap<String, String> {
        let live = lock(&self.environ).clone();
        let inherited = self
            .inherited
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        ghost_core::environment::resolve(&self.started_env, &live, &inherited)
    }

    pub fn models(&self) -> Option<Arc<DictationModels>> {
        lock(&self.models).clone()
    }

    pub fn set_models(&self, models: Option<DictationModels>) {
        let ready = models.is_some();
        *lock(&self.models) = models.map(Arc::new);
        self.state.set_models_ready(ready);
    }

    pub fn wake_model_loader(&self) {
        self.models_wake.notify_waiters();
    }

    pub fn passwords(&self) -> Option<Arc<Passwords>> {
        self.passwords.get().cloned()
    }

    pub fn attach_passwords(&self, vault: Arc<Passwords>) {
        let _ = self.passwords.set(vault);
        self.sync_vault_into_env();
    }

    pub fn sync_vault_into_env(&self) {
        let Some(vault) = self.passwords.get() else {
            return;
        };
        let mut pairs = Vec::new();
        let mut live = lock(&self.environ);
        for name in vault.names() {
            if let Some(v) = vault.value(&name) {
                pairs.push((name.clone(), v.to_string()));
                live.insert(name, v.to_string());
            }
        }
        ghost_core::redact::also_redact("vault", pairs);
    }

    pub fn dictation_key(self: &Arc<Self>) -> Arc<KeyDesk> {
        self.dictation_key
            .get_or_init(|| KeyDesk::new(Arc::downgrade(self)))
            .clone()
    }

    pub fn dictation_history(self: &Arc<Self>) -> Arc<HistoryStore> {
        self.dictation_history
            .get_or_init(|| {
                let path = self.cfg().dictation_history_path();
                let retention = self.dictation_key().choice().history_retention;
                HistoryStore::open(path, retention)
            })
            .clone()
    }

    pub fn dictation(self: &Arc<Self>) -> Arc<Dictation> {
        self.dictation
            .get_or_init(|| {
                let desk = self.dictation_key();
                let history = self.dictation_history();
                let d_weak: Weak<Daemon> = Arc::downgrade(self);
                let muter = Arc::new(PausePlayers::new(
                    Arc::new(SinkMute::new()),
                    self.ports.players.clone(),
                    Arc::new({
                        let d = d_weak.clone();
                        move || d.upgrade().is_some_and(|d| d.cfg().pause_players)
                    }),
                    Arc::new(|| false),
                ));
                let host = Arc::new(DaemonHost { d: d_weak.clone() });
                let notes = self
                    .ports
                    .dictation_notes
                    .clone()
                    .unwrap_or_else(|| Arc::new(DesktopNotes::default()));
                let shell = self
                    .ports
                    .dictation_shell
                    .clone()
                    .unwrap_or_else(|| Arc::new(GnomeShellInput::default()));
                let parts = Parts {
                    typer: Arc::new(PortalTyper(Arc::downgrade(&desk))),
                    reviewer: Arc::new(ModelReviewer {
                        d: d_weak.clone(),
                        desk: Arc::downgrade(&desk),
                    }),
                    live: Arc::new(DeskLive(d_weak)),
                    muter,
                    escape: Arc::new(PortalEscape::new(Arc::downgrade(&desk))),
                    focus: Arc::new(crate::dictation::focus::AtspiFocus::default()),
                    shell,
                    history,
                };
                Dictation::with_parts(host, notes, parts, LIMIT)
            })
            .clone()
    }

    pub fn speech_models(self: &Arc<Self>) -> Arc<SpeechModelsDesk> {
        self.speech_models
            .get_or_init(|| SpeechModelsDesk::new(Arc::downgrade(self)))
            .clone()
    }

    pub fn input_spec(&self) -> ghost_audio::InputSpec {
        let cfg = self.cfg();
        let facts = (self.ports.sound_facts)();
        let plan = microphone::plan(
            cfg.input_device.as_deref(),
            None,
            cfg.output_device.as_deref(),
            facts.as_ref(),
        );
        plan.session
    }

    pub async fn set_listening(
        self: &Arc<Self>,
        listening: bool,
        minutes: Option<u32>,
    ) -> Result<Option<NotListening>, String> {
        let next = if listening {
            self.mic.on().map_err(|e| e.to_string())?
        } else {
            self.mic.off(minutes).map_err(|e| e.to_string())?
        };
        let view = not_listening_view(next, Utc::now());
        self.state.set_not_listening(view.clone());
        if !listening && let Some(dict) = self.dictation.get() {
            dict.cancel(ghost_api::dictation::DictationReason::ListeningTurnedOff)
                .await;
        }
        Ok(view)
    }

    /// Build the Axum `Deps` wired to this daemon.
    pub fn api_deps(self: &Arc<Self>) -> Arc<Deps> {
        let cfg = self.cfg();
        let mut deps = Deps::minimal(self.state.clone(), Arc::new(DaemonController(self.clone())));
        deps.devices = Some(self.ports.devices.clone());
        let desk = self.dictation_key();
        let d_weak = Arc::downgrade(self);
        deps.dictation = Some(Arc::new(DictationDesk(self.dictation())));
        deps.dictation_key = Some(Arc::new(KeyPort(desk.clone())));
        deps.dictation_history = Some(Arc::new(HistoryPort {
            store: self.dictation_history(),
            reviewer: Arc::new(ModelReviewer {
                d: d_weak,
                desk: Arc::downgrade(&desk),
            }),
            desk: Arc::downgrade(&desk),
        }));
        deps.speech_models = Some(self.speech_models());
        deps.passwords = self.passwords();
        deps.environ = Some(self.environ.clone());
        deps.started_env = self.started_env.clone();
        deps.inherited = Some(self.inherited.clone());
        deps.settings_path = Some(cfg.settings_path);
        if let Some(r) = self.reports.get() {
            deps.reports = Some(Arc::new(DaemonReports(r.clone())));
        }
        deps.uninstall = Some(Arc::new(DaemonUninstall));
        Arc::new(deps)
    }

    /// Run the daemon until `shutdown` resolves.
    pub async fn run(
        self: Arc<Self>,
        shutdown: impl std::future::Future<Output = ()> + Send + 'static,
    ) -> anyhow::Result<()> {
        let cfg = self.cfg();
        std::fs::create_dir_all(&cfg.config_dir)?;
        std::fs::create_dir_all(&cfg.data_dir)?;
        std::fs::create_dir_all(&cfg.cache_dir)?;

        // Restore listening switch from disk.
        if let Ok(state) = self.mic.attach(cfg.listening_path()) {
            self.state
                .set_not_listening(not_listening_view(state, Utc::now()));
        }

        // Debug audio flag.
        if cfg.debug_audio {
            crate::dictation::stt::enable_debug_audio(true);
            self.state.set_debug_audio(Some(DebugAudioMark {
                log_path: cfg.debug_audio_log().display().to_string(),
            }));
        }

        // Open password vault if not already attached.
        if self.passwords.get().is_none() {
            let vault = crate::passwords::open_passwords(&cfg);
            self.attach_passwords(vault);
        }

        // Start error reporter.
        let env_snap = self.env();
        let reporter = Arc::new(crate::reports::reporter(&cfg.data_dir, |k| {
            env_snap.get(k).cloned()
        }));
        let _ = self.reports.set(reporter.clone());
        crate::reports::start(reporter);

        // Start dictation portal key binding (and recover muted sink from any prior crash).
        let _ = self.dictation();
        self.dictation_key().start().await;

        // Spawn background model loader (retries when speech_models finishes downloading).
        let loader_d = self.clone();
        tokio::spawn(async move {
            loop {
                let cfg = loader_d.cfg();
                let load = loader_d.ports.load_models.clone();
                let res = tokio::task::spawn_blocking(move || load(&cfg)).await;
                match res {
                    Ok(Ok(models)) => {
                        loader_d.set_models(Some(models));
                        info!("dictation models ready (Parakeet + Silero)");
                        break;
                    }
                    Ok(Err(e)) => {
                        warn!("speech models not ready yet: {e}");
                    }
                    Err(e) => {
                        warn!("model loader task failed: {e}");
                    }
                }
                tokio::select! {
                    () = loader_d.stop.cancelled() => break,
                    () = loader_d.models_wake.notified() => {}
                    () = tokio::time::sleep(Duration::from_secs(30)) => {}
                }
            }
        });

        self.state.set_phase(Phase::Passive);

        let router = ghost_api::router(self.api_deps());
        let stop = self.stop.clone();
        let d_stop = self.clone();
        let graceful = async move {
            shutdown.await;
            stop.cancel();
            d_stop.state.set_phase(Phase::Stopped);
            if let Some(dict) = d_stop.dictation.get() {
                dict.cancel(ghost_api::dictation::DictationReason::Stopping)
                    .await;
            }
        };

        info!(socket = %cfg.api_socket.display(), "ghostd listening");
        ghost_api::serve(&cfg.api_socket, router, graceful)
            .await
            .map_err(|e| anyhow::anyhow!("control API server failed: {e}"))?;
        Ok(())
    }
}

struct DaemonReports(Arc<ghost_reports::Reporter>);

#[async_trait::async_trait]
impl ReportsPort for DaemonReports {
    fn view(&self) -> ReportsView {
        crate::reports::view(&self.0)
    }

    fn set(&self, on: bool) -> Result<ReportsView, String> {
        self.0.set(on).map_err(|e| e.to_string())?;
        Ok(crate::reports::view(&self.0))
    }

    async fn send_test(&self) -> ReportTestView {
        crate::reports::send_test(&self.0).await
    }
}

struct DaemonUninstall;

impl UninstallPort for DaemonUninstall {
    fn view(&self) -> ghost_api::uninstall::UninstallView {
        match crate::uninstall::places_now() {
            Ok(p) => {
                let items = ghost_core::leftovers::inventory(&p, &ghost_core::leftovers::FilesOnly);
                let finish = crate::uninstall::finish_now(None);
                crate::uninstall::view(&p, &items, &finish)
            }
            Err(_) => ghost_api::uninstall::UninstallView {
                categories: Vec::new(),
                install: "checkout".into(),
                finish: String::new(),
            },
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::path::Path;

    pub fn daemon(root: &Path) -> Arc<Daemon> {
        let cfg = Config::for_dir(root);
        let state = Arc::new(DaemonState::new("test"));
        let ports = DaemonPorts {
            sound_facts: Arc::new(|| None),
            play: Arc::new(|_, _, _| Box::pin(async { Ok(()) })),
            dictation_shell: Some(Arc::new(crate::dictation::shell::NoShellInput)),
            ..Default::default()
        };
        Daemon::with_parts(cfg, state, HashMap::new(), Inherited::default(), ports)
    }
}
