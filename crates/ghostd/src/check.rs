//! `ghostd check`: what this build is, the vault, the model connection, the policy,
//! Ghost's folder (the watches and hooks, each hook's fixtures and password, what an
//! older layout left; ADR 0035), the apps as they connect, the skills and the
//! confirmation classifier. Prints what it finds; exits 1 on a problem. The same
//! describers feed the daemon's log at start and Ghost's own items on the waiting list
//! (`ghost_problems`, ADR 0029).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ghost_core::apps::{APPS_FILE, AppSpec, Apps, load_apps};
use ghost_core::connection::ModelConnection;
use ghost_core::folder::Folder;
use ghost_core::hooks::{ItemsFactory, Scheme, Secrets, run_fixtures};
use ghost_core::jev::{JevClient, JevOptions};
use ghost_core::passwords::{Keyring, SharedEnviron};
use ghost_core::policy::AutonomyPolicy;
use ghost_core::routes::RoutePolicy;
use ghost_core::signin::{SignIns, auth_for_apps};
use ghost_core::skills::Skills;
use ghost_core::waiting::Items;
use ghost_core::watches::WaitingItems;
use ghost_voice::VoiceSettings;

use crate::build_info;
use crate::config::GhostdSettings;
use crate::passwords::{KEYRING_WAITS, check_passwords, keyring_waits, open_passwords};
use crate::wake::wake_model_paths;

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Each watch's and hook's declared urgency, by its items' source.
pub fn declared_urgency(folder: &Folder) -> BTreeMap<String, String> {
    let mut out: BTreeMap<String, String> = folder
        .watches
        .values()
        .map(|w| (w.source(), w.urgency.clone()))
        .collect();
    out.extend(
        folder
            .hooks
            .values()
            .map(|h| (h.source(), h.urgency.clone())),
    );
    out
}

pub fn describe_routes(p: &RoutePolicy) -> String {
    let quiet = p.quiet_hours.map_or(String::new(), |(from, to)| {
        format!(", quiet {}-{}", from.format("%H:%M"), to.format("%H:%M"))
    });
    let enabled: Vec<&str> = p.enabled.iter().map(|r| r.as_str()).collect();
    format!(
        "routes: {}; escalate after {} min{quiet}",
        enabled.join(", "),
        p.escalate_after
    )
}

/// One line per watch for the log and `ghostd check`.
pub fn describe_watches(folder: &Folder) -> Vec<String> {
    folder
        .watches
        .values()
        .map(|w| {
            let mut steps = "check".to_string();
            if w.jev.is_some() {
                steps.push_str(", jev");
            }
            if w.model.is_some() {
                steps.push_str(", model");
            }
            // `"response": "act"` keeps the item and tells only what the run answers.
            let response = match (w.response, w.act.is_some()) {
                (ghost_core::watches::Choice::Tell, true) => "tell and act",
                (_, true) => "act",
                (r, false) => r.as_str(),
            };
            format!(
                "watch {}: {}.{} every {}s, {steps}, {response}",
                w.name, w.app, w.read, w.every
            )
        })
        .collect()
}

fn scheme(s: Scheme) -> &'static str {
    match s {
        Scheme::Github => "github",
        Scheme::Hmac => "hmac",
    }
}

fn items_factory() -> ItemsFactory {
    Arc::new(|store| Arc::new(Items::new(store)) as Arc<dyn WaitingItems>)
}

/// `ghostd check` for Ghost's folder (ADR 0035): the watches and hooks, each hook's
/// fixtures and password, and what in the folder doesn't read or is no longer read (an
/// older layout's department.json, memory.md, docs/, departments/). Prints the lines;
/// returns the problems.
pub async fn check_folder(
    config_dir: &Path,
    secrets: &dyn Secrets,
    out: &mut dyn Write,
) -> Vec<String> {
    let folder = Folder::new(config_dir);
    let mut problems = Vec::new();
    let _ = writeln!(out, "folder: {}", folder.path.display());
    for problem in &folder.problems {
        let _ = writeln!(out, "  problem: {problem}");
        problems.push(problem.clone());
    }
    for line in describe_watches(&folder) {
        let _ = writeln!(out, "{line}");
    }
    let factory = items_factory();
    for h in folder.hooks.values() {
        let failures = run_fixtures(h, None, &factory).await;
        let _ = writeln!(
            out,
            "hook {}: {}, {} event(s), {}",
            h.name,
            scheme(h.verify),
            h.events.len(),
            if failures.is_empty() {
                "fixtures pass".to_string()
            } else {
                format!("{} fixture(s) fail", failures.len())
            }
        );
        problems.extend(failures.iter().map(|f| format!("hook {}: {f}", h.name)));
        let name = h.secret_name();
        if secrets.secret(&name).is_none_or(|s| s.is_empty()) {
            problems.push(format!("hook {}: password {name} is not set", h.name));
        }
    }
    problems
}

/// `ghostd check` for the model files `ghostd run` would load, or the script or the step
/// that gets each one there (docs/releasing.md, "The speech models"): the four the bundle
/// carries, through `resolve` (`ghost_infer::models`; `GHOST_SILERO_MODEL` and
/// `GHOST_SMART_TURN_MODEL` name their own), Parakeet in Ghost's cache (or `GHOST_STT_DIR`;
/// the Hugging Face cache for int8), Kokoro in Ghost's cache (or `GHOST_TTS_MODEL_PATH` and
/// `GHOST_TTS_VOICES_PATH`), and in onnx wake mode the trained "hey ghost" classifier.
/// `espeak-ng: 1.51, data at <folder> (the bundle's)`.
pub fn espeak_line(e: &ghost_infer::espeak::Espeak) -> String {
    use ghost_infer::espeak::Source;
    let from = match e.source() {
        Source::Setting => "GHOST_ESPEAK_DATA",
        Source::Bundle => "the bundle's",
        Source::System => "the system's",
        Source::Default => "the library's default",
    };
    format!(
        "espeak-ng: {}, data at {} ({from})",
        e.version(),
        e.data_path().display()
    )
}

/// Prints the lines; returns the problems.
pub fn check_models(
    cfg: &GhostdSettings,
    voice: &VoiceSettings,
    env: &HashMap<String, String>,
    resolve: &dyn Fn(&str) -> ghost_infer::Result<PathBuf>,
    out: &mut dyn Write,
) -> Vec<String> {
    use ghost_infer::models::{ENV_VAR, FILES, SILERO, SMART_TURN};
    let mut problems = Vec::new();
    let mut found: Vec<PathBuf> = Vec::new();
    let set = |var: &str| env.get(var).is_some_and(|v| !v.trim().is_empty());
    for name in FILES {
        let named = match name {
            SILERO if set("GHOST_SILERO_MODEL") => {
                Some(("GHOST_SILERO_MODEL", voice.silero_model.clone()))
            }
            SMART_TURN if set("GHOST_SMART_TURN_MODEL") => {
                Some(("GHOST_SMART_TURN_MODEL", voice.smart_turn_model.clone()))
            }
            _ => None,
        };
        match named {
            Some((_, path)) if path.is_file() => found.push(path),
            Some((var, path)) => problems.push(format!(
                "{name}: {var} names {}, which is not there",
                path.display()
            )),
            None => match resolve(name) {
                Ok(path) if path.is_file() => found.push(path),
                Ok(path) => problems.push(format!(
                    "{name}: {} is not there ({ENV_VAR} names its folder)",
                    path.display()
                )),
                Err(e) => problems.push(e.to_string()),
            },
        }
    }
    if !found.is_empty() {
        let folders: BTreeSet<PathBuf> = found
            .iter()
            .filter_map(|p| p.parent().map(Path::to_path_buf))
            .collect();
        let shown: Vec<String> = if folders.len() == 1 {
            folders.iter().map(|f| f.display().to_string()).collect()
        } else {
            found.iter().map(|p| p.display().to_string()).collect()
        };
        let _ = writeln!(out, "models: {}", shown.join(", "));
    }

    let paths = voice.parakeet_paths();
    if paths.encoder.is_file() {
        let dir = paths.encoder.parent().unwrap_or(&paths.encoder);
        let _ = writeln!(out, "parakeet: {}", dir.display());
    } else {
        problems.push(format!(
            "Parakeet: {} is not there (the app downloads it in its first run, or `ghostd \
             models fetch`; GHOST_STT_DIR names its folder)",
            paths.encoder.display()
        ));
    }

    let kokoro = voice.kokoro_paths();
    if kokoro.model.is_file() && kokoro.voices.is_file() {
        let dir = kokoro.model.parent().unwrap_or(&kokoro.model);
        let _ = writeln!(out, "kokoro: {}", dir.display());
    } else {
        problems.push(format!(
            "Kokoro's files are not there ({}, {}); the app downloads them in its first run, \
             or `ghostd models fetch`, or set GHOST_TTS_MODEL_PATH and GHOST_TTS_VOICES_PATH",
            kokoro.model.display(),
            kokoro.voices.display()
        ));
    }

    // ADR 0053: the windowed voice, when asked for. Missing, Ghost speaks with the whole
    // render, so it is a problem to fix and not a reason to stop.
    if voice.tts_stream == ghost_voice::config::TtsStream::Windowed {
        let halves = voice.kokoro_halves_paths();
        if halves.exist() {
            let dir = halves.encoder.parent().unwrap_or(&halves.encoder);
            let _ = writeln!(out, "kokoro windowed: {}", dir.display());
        } else {
            problems.push(format!(
                "GHOST_TTS_STREAM=windowed but Kokoro's halves are not there ({}, {}); \
                 scripts/models.sh kokoro-windowed makes them, and until then Ghost speaks \
                 with the whole render",
                halves.encoder.display(),
                halves.decoder.display()
            ));
        }
    }

    // ADR 0065: a retrained detector is loaded only when it matches its card and wakes no
    // more often than the shipped one on any set the card measured.
    if let Some(name) = cfg.retrained_detector() {
        match crate::wake_detectors::load(&cfg.data_dir, name) {
            Ok(i) => {
                let _ = writeln!(
                    out,
                    "wake detector: {name} (threshold {:.2}, floor {:.2})",
                    i.card.threshold, i.card.floor
                );
            }
            Err(e) => problems.push(format!(
                "{e}; Ghost hears with the shipped detector until it is fixed                  (`ghostd detector use shipped` clears GHOST_WAKE_DETECTOR)"
            )),
        }
    }
    if cfg.wake_mode == "onnx" {
        let (hey, address) = wake_model_paths(cfg, voice);
        if hey.is_file() {
            let _ = writeln!(
                out,
                "wake models: {}, {} for Ghost by name",
                hey.display(),
                address.len()
            );
        } else {
            problems.push(format!(
                "GHOST_WAKE_MODE=onnx but there is no model at {}; Ghost ships one (run \
                 scripts/models.sh, or reinstall), or set GHOST_WAKE_MODEL_PATH, or \
                 GHOST_WAKE_MODE=transcript",
                hey.display()
            ));
        }
    }
    problems
}

/// What `ghost_problems` needs of the apps: each as declared, and how it is now.
pub trait AppStates {
    fn specs(&self) -> Vec<AppSpec>;
    /// connected, connecting, needs_sign_in, needs_client, failed or stopped.
    fn state(&self, name: &str) -> &'static str;
    fn problem(&self, name: &str) -> Option<String>;
}

impl AppStates for Apps {
    fn specs(&self) -> Vec<AppSpec> {
        Apps::specs(self)
    }

    fn state(&self, name: &str) -> &'static str {
        Apps::state(self, name)
    }

    fn problem(&self, name: &str) -> Option<String> {
        Apps::problem(self, name)
    }
}

/// Ghost's own trouble, for the waiting list (ADR 0029): a keyring to unlock or
/// passwords still in plain files (ADR 0036), an app that isn't connected or wants the
/// operator to sign in again, a file in Ghost's folder that doesn't read or is no longer
/// read (ADR 0035).
pub fn ghost_problems(
    apps: &dyn AppStates,
    folder_problems: &[String],
    passwords: &[(String, String)],
) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = passwords.to_vec();
    for spec in apps.specs() {
        let name = &spec.name;
        let state = apps.state(name);
        if state == "connected" {
            continue;
        }
        if state == "needs_sign_in" {
            // Its own key: the waiting list's one action for it is Sign in again.
            out.push((
                format!("app:{name}:sign-in"),
                format!("{} needs you to sign in again", spec.shown()),
            ));
        } else if state == "needs_client" {
            // The sign-in's own sentence: which service, and what to do (ADR 0076).
            out.push((
                format!("app:{name}:client"),
                apps.problem(name).unwrap_or_else(|| {
                    format!("{} needs a client ID of your own to sign in", spec.shown())
                }),
            ));
        } else {
            let why = apps
                .problem(name)
                .unwrap_or_else(|| "not connected".to_string());
            out.push((
                format!("app:{name}"),
                format!("{} isn't connected: {why}", spec.shown()),
            ));
        }
    }
    if let Some(first) = folder_problems.first() {
        out.push((
            "folder".to_string(),
            format!("Ghost's folder has a problem: {first}"),
        ));
    }
    out
}

/// Each app as connected: its reads and changes, and the changes Ghost's own
/// permissions block or ask about (ADR 0034).
pub fn describe_apps(apps: &Apps, policy: &AutonomyPolicy) -> Vec<String> {
    let mut lines = Vec::new();
    for spec in apps.specs() {
        let name = &spec.name;
        let live = apps.app(name).filter(|a| a.connected());
        let Some(live) = live else {
            lines.push(format!(
                "  app {name} ({}): not connected: {}",
                spec.transport(),
                apps.problem(name).unwrap_or_default()
            ));
            continue;
        };
        let reads = live.reads().len();
        let changes = live.changes();
        let careful: Vec<String> = changes
            .iter()
            .filter_map(|t| match policy.resolve(name, &t.name, None) {
                ghost_core::levels::Autonomy::Deny => Some(format!("{}=block", t.name)),
                ghost_core::levels::Autonomy::Confirm => Some(format!("{}=ask", t.name)),
                _ => None,
            })
            .collect();
        let mut line = format!(
            "  app {name} ({}): {reads} reads, {} changes",
            spec.transport(),
            changes.len()
        );
        if !careful.is_empty() {
            line.push_str("; ");
            line.push_str(&careful.join(", "));
        }
        lines.push(line);
    }
    lines
}

pub fn describe_skills(skills: &Skills, connected: &BTreeSet<String>) -> String {
    let items: Vec<String> = skills
        .all()
        .iter()
        .map(|s| {
            let missing = s.missing(connected.iter());
            let where_ = if s.source == "ghost" {
                String::new()
            } else {
                format!(" ({})", s.source)
            };
            let mut note = s
                .problem
                .as_ref()
                .map_or(String::new(), |p| format!(" [problem: {p}]"));
            if !missing.is_empty() {
                note.push_str(&format!(" [needs {}]", missing.join(", ")));
            }
            format!("{}{where_}{note}", s.name)
        })
        .collect();
    format!(
        "skills: {} (in {})",
        if items.is_empty() {
            "none".to_string()
        } else {
            items.join(", ")
        },
        skills.ghost_dir.display()
    )
}

/// `ghostd check`. `cfg` is the settings the process environment gave; the vault's
/// passwords are read on top of it, as the daemon reads them (ADR 0036). The exit code.
pub async fn check_command(
    cfg: &GhostdSettings,
    keyring: Arc<dyn Keyring>,
    out: &mut dyn Write,
) -> i32 {
    match check_run(cfg, keyring, out).await {
        Err(code) => code,
        Ok(problems) if problems.is_empty() => {
            let _ = writeln!(out, "config ok");
            0
        }
        Ok(problems) => {
            let _ = writeln!(out, "{}", problems.join("\n"));
            1
        }
    }
}

/// `ghostd check --json`: the same checks, as `{"lines": [...], "problems": [...]}` on one
/// line, for Settings › Developer's Run Ghost's checks. The exit code as the text form's.
pub async fn check_json(
    cfg: &GhostdSettings,
    keyring: Arc<dyn Keyring>,
    out: &mut dyn Write,
) -> i32 {
    let mut buf = Vec::new();
    let (problems, code) = match check_run(cfg, keyring, &mut buf).await {
        Err(code) => (Vec::new(), code),
        Ok(p) => {
            let code = i32::from(!p.is_empty());
            (p, code)
        }
    };
    let lines: Vec<String> = String::from_utf8_lossy(&buf)
        .lines()
        .map(str::to_string)
        .collect();
    let _ = writeln!(
        out,
        "{}",
        serde_json::json!({"lines": lines, "problems": problems, "code": code})
    );
    code
}

/// Every check, its lines written to `out`; the problems found, or the exit code when the
/// vault could not be opened at all.
async fn check_run(
    cfg: &GhostdSettings,
    keyring: Arc<dyn Keyring>,
    out: &mut dyn Write,
) -> Result<Vec<String>, i32> {
    // The vault first (ADR 0036): Ghost's settings read its passwords from this
    // environment, so they are read after it.
    let environ: SharedEnviron = Arc::new(Mutex::new(HashMap::new()));
    // Off this runtime's thread, as `ghostd run` opens it: the keyring is a blocking
    // client with a runtime of its own (crates/ghost-core passwords).
    let vault = {
        let cfg = cfg.clone();
        let environ = Arc::clone(&environ);
        match tokio::task::spawn_blocking(move || open_passwords(&cfg, keyring, environ)).await {
            Ok(vault) => vault,
            Err(_) => {
                let _ = writeln!(out, "passwords: the vault could not be opened");
                return Err(1);
            }
        }
    };
    let process: HashMap<String, String> = std::env::vars().collect();
    let vault_values = environ.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let mut env = process.clone();
    env.extend(vault_values.clone());
    let cfg = GhostdSettings::from_env(&env).unwrap_or_else(|_| cfg.clone());
    // #137: what Ghost would read, a provider's key only this shell holds left out unless
    // chosen (`GHOST_LLM_FROM_ENV`), and said by name.
    let file = ghost_core::envfile::read_env(&cfg.settings_path).unwrap_or_default();
    let env = ghost_core::environment::as_ghost_reads(&process, &vault_values, &file);
    let offered = ghost_core::environment::Inherited::from_start(&process, &file)
        .withheld(&process, &vault_values);
    if !offered.is_empty() {
        let names: Vec<String> = offered.into_iter().collect();
        let _ = writeln!(
            out,
            "environment: {} set in this shell, not used: nobody chose {} for Ghost \
             (GHOST_LLM_FROM_ENV)",
            crate::environment_keys::and_list(&names),
            if names.len() == 1 { "it" } else { "them" }
        );
    }

    let build = build_info::detect(None, None, None);
    let _ = writeln!(out, "version: {}", build_info::describe(VERSION, &build));
    let mut problems = check_passwords(&vault, &cfg, out);
    let locked = KEYRING_WAITS.contains(&vault.state());

    // The model connection (ADR 0037). The voice's own settings (the TTS engine, the
    // trained wake detectors) are the pipeline's and are checked where it loads them.
    let connection = ModelConnection::from_env(&env);
    let _ = writeln!(out, "llm: {}", connection.target(&env).describe());
    problems.extend(connection.problems(&env, locked));
    let _ = writeln!(out, "wake: {}", cfg.wake_mode);
    // The models' runtime (W10 of #39): the library `ghostd run` would load, or why not.
    match ghost_infer::runtime::resolve_for_process() {
        Ok(path) => {
            let _ = writeln!(out, "onnxruntime: {}", path.display());
        }
        Err(e) => problems.push(e.to_string()),
    }
    // The model files: the four the bundle carries, through `ghost_infer::models`;
    // Parakeet, Kokoro and the trained wake classifiers where they stay. A missing one
    // names the script or the step that gets it there (docs/releasing.md), never a panic.
    match VoiceSettings::from_vars(|name| env.get(name).cloned()) {
        Ok(voice) => {
            problems.extend(check_models(
                &cfg,
                &voice,
                &env,
                &ghost_infer::models::resolve_for_process,
                out,
            ));
            // #168: Kokoro's tokenizer, espeak-ng, with the data Ghost chose for it: started
            // here as `ghostd run` starts it, before any model is downloaded.
            match ghost_voice::pipeline::espeak_ready(&voice) {
                Ok(e) => {
                    let _ = writeln!(out, "{}", espeak_line(e));
                }
                Err(e) => problems.push(e.plain()),
            }
            // ADR 0064: the machine's case and what Ghost listens on. Said, never a
            // problem: a machine without sound devices still passes (`make deploy`).
            for line in crate::microphone::check_lines(
                voice.input_device.as_deref(),
                voice.wake_input_device.as_deref(),
                voice.output_device.as_deref(),
            ) {
                let _ = writeln!(out, "{line}");
            }
        }
        Err(e) => problems.push(format!("voice settings: {e}")),
    }

    let autonomy = match AutonomyPolicy::load_runtime(&cfg.policy_path) {
        Ok(p) => {
            let _ = writeln!(
                out,
                "tools: automatic, notification routes from {}",
                p.source
            );
            p
        }
        Err(e) => {
            problems.push(format!("policy: {e}"));
            AutonomyPolicy::default()
        }
    };
    problems.extend(check_folder(&cfg.config_dir, &env, out).await);
    // The schedules and the watches that act (ADR 0047): each one's agent and time.
    problems.extend(crate::schedules::check_schedules(&cfg, out));

    let apps_file = load_apps(&cfg.config_dir.join(APPS_FILE));
    for problem in &apps_file.problems {
        let _ = writeln!(out, "  problem: {problem}");
        problems.push(problem.clone());
    }
    if !apps_file.apps.is_empty() {
        let signins = SignIns::new(cfg.data_dir.join("apps")).with_port(cfg.signin_port);
        let apps = Apps::new(
            apps_file.apps.clone(),
            Arc::new(env.clone()),
            Some(auth_for_apps(&signins)),
        );
        apps.connect().await;
        let lines = describe_apps(&apps, &autonomy);
        apps.close().await;
        let _ = writeln!(out, "apps:");
        for line in lines {
            let _ = writeln!(out, "{line}");
            if line.contains("not connected") {
                problems.push(line.trim().to_string());
            }
        }
    }

    let skills = Skills::new(&cfg.skills_dir, Some(&cfg.home_skills_dir));
    let connected: BTreeSet<String> = apps_file.apps.iter().map(|a| a.name.clone()).collect();
    let _ = writeln!(out, "{}", describe_skills(&skills, &connected));
    problems.extend(
        skills
            .all()
            .iter()
            .filter_map(|s| s.problem.as_ref().map(|p| format!("skill {}: {p}", s.name))),
    );

    let options = JevOptions {
        timeout: Duration::from_secs_f64(cfg.jev_deadline_secs.max(0.1)),
        ..JevOptions::default()
    };
    match JevClient::from_env(&cfg.jev, &env, options) {
        Ok(Some(jev)) => {
            let _ = writeln!(
                out,
                "confirmation: jev via {} (regex fallback)",
                jev.provider()
            );
        }
        Ok(None) => {
            let _ = writeln!(out, "confirmation: regex");
        }
        Err(e) => problems.push(e.to_string()),
    }

    let with_passwords: BTreeSet<String> = apps_file
        .apps
        .iter()
        .filter(|s| !s.secrets().is_empty())
        .map(|s| s.name.clone())
        .collect();
    let model_password: BTreeSet<String> = std::iter::once(connection.password.clone())
        .filter(|p| !p.is_empty())
        .collect();
    let (problems, waits) = keyring_waits(&vault, &problems, &with_passwords, &model_password);
    for w in waits {
        let _ = writeln!(
            out,
            "passwords: warning: waits for the keyring: {}",
            w.trim()
        );
    }
    Ok(problems)
}

// --- Settings › Developer's Run Ghost's checks -------------------------------------------------

/// How long `ghostd check` may take before the desktop is told it did not finish: it connects
/// every app, each within its own `connect_timeout`.
pub const CHECKS_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

/// Runs `ghostd check --json` as its own process, exactly as the terminal would (the vault,
/// the settings, the folder, the models, the apps), with Ghost's environment less every
/// password (`child_env`). The operator's control API only (`POST /developer/checks`).
pub struct ChecksDesk {
    /// The `ghostd` to run: this one.
    pub exe: std::path::PathBuf,
    /// Its environment.
    pub env: Arc<dyn Fn() -> Vec<(String, String)> + Send + Sync>,
}

impl ChecksDesk {
    pub fn this_process() -> Self {
        Self {
            exe: std::env::current_exe().unwrap_or_else(|_| "ghostd".into()),
            env: Arc::new(|| ghost_core::redact::child_env(std::env::vars())),
        }
    }
}

/// `ghostd check --json`'s output as the desktop shows it: problems first, then warnings,
/// then the rest; every line redacted against the vault.
pub fn checks_view(
    out: &str,
    code: i32,
    secs: f64,
) -> Result<ghost_api::developer::ChecksView, String> {
    use ghost_api::developer::{CheckLine, ChecksView};
    let v: serde_json::Value = out
        .lines()
        .rev()
        .find_map(|l| serde_json::from_str(l).ok())
        .ok_or_else(|| "ghostd check said nothing Ghost could read".to_string())?;
    let strings = |key: &str| -> Vec<String> {
        v[key]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str())
                    .map(ghost_core::redact::redact_text)
                    .collect()
            })
            .unwrap_or_default()
    };
    let problems = strings("problems");
    let mut lines: Vec<CheckLine> = problems
        .iter()
        .map(|p| CheckLine {
            problem: true,
            warning: false,
            text: p.clone(),
        })
        .collect();
    let rest: Vec<String> = strings("lines")
        .into_iter()
        .filter(|l| {
            let t = l.trim();
            !t.is_empty() && !t.starts_with("problem:") && !problems.iter().any(|p| p.trim() == t)
        })
        .collect();
    let (warnings, plain): (Vec<String>, Vec<String>) =
        rest.into_iter().partition(|l| l.contains("warning"));
    lines.extend(warnings.into_iter().map(|text| CheckLine {
        problem: false,
        warning: true,
        text,
    }));
    lines.extend(plain.into_iter().map(|text| CheckLine {
        problem: false,
        warning: false,
        text,
    }));
    Ok(ChecksView {
        ok: code == 0 && problems.is_empty(),
        code,
        problems: problems.len(),
        lines,
        secs: (secs * 10.0).round() / 10.0,
    })
}

#[async_trait::async_trait]
impl ghost_api::developer::ChecksPort for ChecksDesk {
    async fn run(&self) -> Result<ghost_api::developer::ChecksView, String> {
        let began = std::time::Instant::now();
        let mut cmd = tokio::process::Command::new(&self.exe);
        cmd.arg("check")
            .arg("--json")
            .env_clear()
            .envs((self.env)())
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true);
        let out = tokio::time::timeout(CHECKS_TIMEOUT, cmd.output())
            .await
            .map_err(|_| {
                format!(
                    "ghostd check did not finish in {} s",
                    CHECKS_TIMEOUT.as_secs()
                )
            })?
            .map_err(|e| format!("ghostd check could not start: {e}"))?;
        checks_view(
            &String::from_utf8_lossy(&out.stdout),
            out.status.code().unwrap_or(1),
            began.elapsed().as_secs_f64(),
        )
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_checks_read_problems_first_then_warnings() {
        let out = serde_json::json!({
            "lines": ["version: 0.1.0", "passwords: warning: waits for the keyring: GITHUB_TOKEN",
                      "apps:", "  github: not connected", "  problem: apps.json: bad entry", "wake: transcript"],
            "problems": ["apps.json: bad entry", "github: not connected"],
            "code": 1,
        });
        let v = super::checks_view(&format!("noise\n{out}\n"), 1, 3.04).unwrap();
        assert!(!v.ok);
        assert_eq!(v.problems, 2);
        assert!(v.lines[0].problem && v.lines[1].problem);
        assert!(v.lines[2].warning, "{:?}", v.lines);
        assert_eq!(v.lines.last().unwrap().text, "wake: transcript");
        assert!(!v.lines.iter().any(|l| l.text.contains("problem:")));
        assert_eq!(v.secs, 3.0);
        assert!(super::checks_view("not json", 1, 0.0).is_err());
    }

    use serde_json::json;

    use super::*;

    #[tokio::test]
    async fn check_names_what_an_older_layout_left_and_reads_none_of_it() {
        // ADR 0035, no migration: `ghostd check` names each file and folder that is no
        // longer read, says where a department.json's watches and hooks go, and fails.
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path();
        let watch = json!({
            "app": "github",
            "read": "list_workflow_runs",
            "items": "runs",
            "fields": {"id": {"at": "id", "type": "int"}},
            "key": "{id}",
            "title": "Run {id}",
        });
        std::fs::write(
            p.join("department.json"),
            json!({"title": "Ghost", "watches": {}}).to_string(),
        )
        .unwrap();
        std::fs::write(p.join("memory.md"), "What every agent knew.\n").unwrap();
        std::fs::create_dir(p.join("docs")).unwrap();
        std::fs::create_dir_all(p.join("departments").join("marketing")).unwrap();
        std::fs::write(p.join("watches.json"), json!({"ci": watch}).to_string()).unwrap();
        let secrets: HashMap<String, String> = HashMap::new();
        let mut out = Vec::new();
        let problems = check_folder(p, &secrets, &mut out).await;
        let out = String::from_utf8(out).unwrap();
        assert_eq!(problems.len(), 4, "{problems:?}");
        let old = problems
            .iter()
            .find(|p| p.contains("department.json"))
            .unwrap();
        assert!(old.contains("not read any more"));
        assert!(old.contains("watches.json") && old.contains("hooks.json"));
        let starts = |name: &str| {
            let path = p.join(name).to_string_lossy().into_owned();
            problems.iter().any(|q| q.starts_with(&path))
        };
        assert!(starts("memory.md"));
        assert!(starts("docs"));
        assert!(starts("departments/marketing"));
        assert!(out.contains("watch ci: github.list_workflow_runs every 60s, check, tell"));
        assert_eq!(out.matches("problem:").count(), 4);
        // a folder in today's shape is fine
        std::fs::remove_file(p.join("department.json")).unwrap();
        std::fs::remove_file(p.join("memory.md")).unwrap();
        std::fs::remove_dir(p.join("docs")).unwrap();
        std::fs::remove_dir(p.join("departments").join("marketing")).unwrap();
        let mut out = Vec::new();
        assert_eq!(
            check_folder(p, &secrets, &mut out).await,
            Vec::<String>::new()
        );
    }

    #[tokio::test]
    async fn a_hook_is_checked_with_its_fixtures_and_its_password() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path();
        std::fs::write(
            p.join("hooks.json"),
            json!({"jobs": crate::hooks_listener::tests::jobs()}).to_string(),
        )
        .unwrap();
        let secrets: HashMap<String, String> = HashMap::new();
        let mut out = Vec::new();
        let problems = check_folder(p, &secrets, &mut out).await;
        let out = String::from_utf8(out).unwrap();
        assert!(
            out.contains("hook jobs: hmac, 1 event(s), 1 fixture(s) fail"),
            "{out}"
        );
        assert!(
            problems
                .iter()
                .any(|q| q.starts_with("hook jobs: no fixtures in"))
        );
        assert!(problems.contains(&"hook jobs: password JOB_SECRET is not set".to_string()));
    }

    struct FakeApps {
        specs: Vec<AppSpec>,
        states: HashMap<&'static str, &'static str>,
        problems: HashMap<&'static str, &'static str>,
    }

    impl AppStates for FakeApps {
        fn specs(&self) -> Vec<AppSpec> {
            self.specs.clone()
        }

        fn state(&self, name: &str) -> &'static str {
            self.states.get(name).copied().unwrap_or("failed")
        }

        fn problem(&self, name: &str) -> Option<String> {
            self.problems.get(name).map(|p| p.to_string())
        }
    }

    #[test]
    fn ghosts_own_problems_are_items_for_the_waiting_list() {
        // ADR 0029, ADR 0034: an app that isn't connected, one that wants a new sign-in, a
        // folder that doesn't read.
        let mut github = AppSpec::runs("github", "x");
        github.title = "GitHub".into();
        let figma = AppSpec::runs("figma", "y");
        let mut linear = AppSpec::at("linear", "https://x");
        linear.title = "Linear".into();
        linear.sign_in = true;
        let apps = FakeApps {
            specs: vec![github, figma, linear],
            states: HashMap::from([
                ("github", "connected"),
                ("figma", "failed"),
                ("linear", "needs_sign_in"),
            ]),
            problems: HashMap::from([
                ("figma", "setting FIGMA_TOKEN is not set"),
                ("linear", "needs sign-in"),
            ]),
        };
        let out = ghost_problems(&apps, &["watches.json: bad json".to_string()], &[]);
        let keys: Vec<&str> = out.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, ["app:figma", "app:linear:sign-in", "folder"]);
        assert_eq!(out[1].1, "Linear needs you to sign in again");
        assert!(out[0].1.contains("FIGMA_TOKEN"));
        assert_eq!(
            out[0].1,
            "Figma isn't connected: setting FIGMA_TOKEN is not set"
        );
        assert_eq!(
            out[2].1,
            "Ghost's folder has a problem: watches.json: bad json"
        );
        assert_eq!(
            ghost_problems(&apps, &[], &[]).last().unwrap().0,
            "app:linear:sign-in"
        );
        let passwords = vec![("passwords:locked".to_string(), "Unlock".to_string())];
        assert_eq!(
            ghost_problems(&apps, &[], &passwords)[0].0,
            "passwords:locked"
        );
    }

    #[test]
    fn an_app_that_needs_a_client_says_what_to_do_not_an_errors_kind() {
        // ADR 0076: the waiting list carries the sign-in's own sentence.
        let mut gh = AppSpec::at("github", "https://api.githubcopilot.com/mcp/");
        gh.title = "GitHub".into();
        gh.sign_in = true;
        let said = ghost_core::signin_clients::needs_a_client(
            "GitHub",
            ghost_core::signin_clients::known_server("https://github.com/login/oauth"),
        );
        let leaked: &'static str = Box::leak(said.clone().into_boxed_str());
        let apps = FakeApps {
            specs: vec![gh],
            states: HashMap::from([("github", "needs_client")]),
            problems: HashMap::from([("github", leaked)]),
        };
        let out = ghost_problems(&apps, &[], &[]);
        assert_eq!(out, vec![("app:github:client".to_string(), said)]);
        assert!(!out[0].1.contains("RegistrationFailed") && !out[0].1.contains("isn't connected"));
    }

    /// A temp home with every model where `ghostd run` would read it: the four small files
    /// in the cache, Parakeet's files in `GHOST_STT_DIR`, Kokoro in the cache's
    /// `kokoro/`, the trained classifier in `wake/`.
    fn models_home() -> (tempfile::TempDir, HashMap<String, String>) {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let cache = home.join(".cache/ghost");
        let models = cache.join("models");
        std::fs::create_dir_all(&models).unwrap();
        for name in ghost_infer::models::FILES {
            std::fs::write(models.join(name), b"m").unwrap();
        }
        let stt = home.join("stt");
        std::fs::create_dir_all(&stt).unwrap();
        std::fs::write(stt.join("encoder-model.onnx"), b"m").unwrap();
        let kokoro = cache.join("kokoro");
        std::fs::create_dir_all(&kokoro).unwrap();
        std::fs::write(kokoro.join("kokoro-v1.0.onnx"), b"m").unwrap();
        std::fs::write(kokoro.join("voices-v1.0.bin"), b"m").unwrap();
        let wake = cache.join("wake");
        std::fs::create_dir_all(&wake).unwrap();
        std::fs::write(wake.join("hey_ghost.onnx"), b"m").unwrap();
        std::fs::write(wake.join("ghost_address.onnx"), b"m").unwrap();
        let env: HashMap<String, String> = [
            ("GHOST_CACHE_DIR".to_string(), cache.display().to_string()),
            ("GHOST_STT_DIR".to_string(), stt.display().to_string()),
        ]
        .into();
        (dir, env)
    }

    fn check_models_in(
        home: &Path,
        env: &HashMap<String, String>,
        wake_mode: &str,
    ) -> (String, Vec<String>) {
        let voice = VoiceSettings::from_vars(|name| env.get(name).cloned()).unwrap();
        let cfg = GhostdSettings {
            wake_mode: wake_mode.into(),
            ..GhostdSettings::default()
        };
        let resolve = |name: &str| {
            ghost_infer::models::resolve(
                name,
                |var| env.get(var).map(std::ffi::OsString::from),
                None,
                Some(home),
            )
        };
        let mut out = Vec::new();
        let problems = check_models(&cfg, &voice, env, &resolve, &mut out);
        (String::from_utf8(out).unwrap(), problems)
    }

    #[test]
    fn every_model_found_is_said_once_by_its_folder_or_where_the_settings_point() {
        let (dir, env) = models_home();
        let (out, problems) = check_models_in(dir.path(), &env, "onnx");
        assert_eq!(problems, Vec::<String>::new(), "{out}");
        let cache = dir.path().join(".cache/ghost");
        assert!(
            out.contains(&format!("models: {}\n", cache.join("models").display())),
            "{out}"
        );
        assert!(
            out.contains(&format!("parakeet: {}\n", dir.path().join("stt").display())),
            "{out}"
        );
        assert!(
            out.contains(&format!("kokoro: {}\n", cache.join("kokoro").display())),
            "{out}"
        );
        assert!(
            out.contains(&format!(
                "wake models: {}, 1 for Ghost by name\n",
                cache.join("wake/hey_ghost.onnx").display()
            )),
            "{out}"
        );
        // Transcript wake needs no classifier, and says nothing about one.
        let (out, problems) = check_models_in(dir.path(), &env, "transcript");
        assert!(problems.is_empty());
        assert!(!out.contains("wake models"));
        // A model the settings name is checked where they point.
        let (dir, mut env) = models_home();
        let own = dir.path().join("own/silero_vad.onnx");
        env.insert("GHOST_SILERO_MODEL".to_string(), own.display().to_string());
        let (_, problems) = check_models_in(dir.path(), &env, "transcript");
        assert_eq!(
            problems,
            vec![format!(
                "silero_vad.onnx: GHOST_SILERO_MODEL names {}, which is not there",
                own.display()
            )]
        );
        std::fs::create_dir_all(own.parent().unwrap()).unwrap();
        std::fs::write(&own, b"m").unwrap();
        let (out, problems) = check_models_in(dir.path(), &env, "transcript");
        assert!(problems.is_empty(), "{problems:?}");
        // Two folders now, so each file is named.
        assert!(
            out.contains(&format!("models: {}, ", own.display())),
            "{out}"
        );
        // A folder GHOST_MODELS_DIR names is taken as given, and checked.
        let mine = dir.path().join("mine");
        env.remove("GHOST_SILERO_MODEL");
        env.insert("GHOST_MODELS_DIR".to_string(), mine.display().to_string());
        let (_, problems) = check_models_in(dir.path(), &env, "transcript");
        assert_eq!(problems.len(), 7, "{problems:?}");
        assert!(
            problems[0].contains("is not there (GHOST_MODELS_DIR names its folder)"),
            "{}",
            problems[0]
        );
    }

    #[test]
    fn a_missing_model_names_the_script_or_the_step_and_nothing_panics() {
        let (dir, env) = models_home();
        let cache = dir.path().join(".cache/ghost");
        std::fs::remove_file(cache.join("models/smart-turn-v3.2-cpu.onnx")).unwrap();
        std::fs::remove_file(cache.join("kokoro/voices-v1.0.bin")).unwrap();
        std::fs::remove_file(cache.join("wake/hey_ghost.onnx")).unwrap();
        // The shipped detector too: with it there, a missing own one is no problem.
        std::fs::remove_file(cache.join("models/hey_ghost.onnx")).unwrap();
        std::fs::remove_dir_all(dir.path().join("stt")).unwrap();
        let (out, problems) = check_models_in(dir.path(), &env, "onnx");
        assert_eq!(problems.len(), 5, "{problems:?}\n{out}");
        assert!(
            problems[0].starts_with("smart-turn-v3.2-cpu.onnx was not found")
                && problems[0].contains("scripts/models.sh")
                && problems[0].contains("GHOST_MODELS_DIR"),
            "{}",
            problems[0]
        );
        assert!(
            problems[1].starts_with("hey_ghost.onnx was not found"),
            "{}",
            problems[1]
        );
        let problems = &problems[1..];
        assert!(
            problems[1].starts_with("Parakeet: ")
                && problems[1].contains("ghostd models fetch")
                && problems[1].contains("GHOST_STT_DIR"),
            "{}",
            problems[1]
        );
        assert!(
            problems[2].starts_with("Kokoro's files are not there")
                && problems[2].contains("ghostd models fetch"),
            "{}",
            problems[2]
        );
        assert!(
            problems[3].starts_with("GHOST_WAKE_MODE=onnx but there is no model at")
                && problems[3].contains("scripts/models.sh"),
            "{}",
            problems[3]
        );
        // The three still there are said by their folder.
        assert!(
            out.contains(&format!("models: {}\n", cache.join("models").display())),
            "{out}"
        );
        assert!(!out.contains("kokoro:"));
    }

    #[test]
    fn the_routes_and_the_urgencies_are_described_as_declared() {
        let p = RoutePolicy {
            escalate_after: 10,
            quiet_hours: Some((
                chrono::NaiveTime::from_hms_opt(22, 0, 0).unwrap(),
                chrono::NaiveTime::from_hms_opt(7, 30, 0).unwrap(),
            )),
            ..RoutePolicy::default()
        };
        assert_eq!(
            describe_routes(&p),
            "routes: digest, phone; escalate after 10 min, quiet 22:00-07:30"
        );
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("hooks.json"),
            json!({"jobs": crate::hooks_listener::tests::jobs()}).to_string(),
        )
        .unwrap();
        let folder = Folder::new(dir.path());
        assert_eq!(
            declared_urgency(&folder),
            BTreeMap::from([("hook:jobs".to_string(), "notify".to_string())])
        );
    }
}
