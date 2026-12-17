//! `ghostd run`: the daemon. `ghostd status|wake|say|sleep|listening|dictate`: clients of its
//! socket.
//! `ghostd passwords`: the vault from the command line. `ghostd check`: the settings,
//! the vault, Ghost's folder and the apps, with a problem as the exit code. `ghostd push`:
//! a signed delivery to the webhook listener (ADR 0027). `ghostd memory`: what its
//! memory is made of (#196). `ghostd latency`: where the turns' time went (ADR 0018). `ghostd llm test`: the provider check of the saved
//! connection (ADR 0056). `ghostd api-schema`: the control API's document.
//! `ghostd reports`: the operator's switch for error reports (ADR 0067).
//! `ghostd debug-audio`: debug mode for an hour (ADR 0074). `ghostd diagnose`: a diagnostic
//! report saved as a file (ADR 0073).
//! `ghostd mcp`: the outside tools connected to Ghost, and the bridge one of them runs
//! (ADR 0048). `ghostd voice serve`: the local voice channel a harness starts, `say` and
//! `ask` over a private socket to the running daemon (ADR 0081). `ghostd version`: what this
//! build is. `ghostd restore-volumes`: what the shell runs before a start and after a stop
//! (ADR 0038).
//!
//! `ghostd perf`: the latency harness (`ghost_voice::perf`, ADR 0018), with the vault's
//! keys. W1 of heka-vault/ghost#39: the daemon starts, opens the control socket and
//! answers `/status` with `starting`. W3 gave it the whole control API over a `Deps` with
//! nothing behind it yet; W8 the foundations in the library (`ghostd::*`); W7 the
//! daemon itself (`ghostd::daemon`).

mod parent;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// Counts what Ghost's own Rust code holds, for `ghostd memory` and `GET /memory` (#196):
/// the system's allocator with one relaxed add or subtract a call.
#[global_allocator]
static ALLOCATOR: ghost_core::memory::Counting = ghost_core::memory::Counting;

use anyhow::Context;
use ghost_api::GhostClient;
use ghost_api::server::default_socket_path;
use ghost_core::passwords::SharedEnviron;
use ghostd::build_info;
use ghostd::check::check_command;
use ghostd::config::runtime_dir;
use ghostd::daemon::{Daemon, LogMirror, Ports, settings_from};
use ghostd::latency::latency_command;
use ghostd::mcp::{mcp_cli, serve_cli};
use ghostd::passwords::{Cli, Redacting, open_passwords, operator_keyring, passwords_cli};
use ghostd::push::push_cli;
use ghostd::{GhostdSettings, wake};
use tokio::sync::Notify;
use tracing::{info, warn};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Set when the parent the shell named is gone: one more way to stop.
static PARENT_GONE: Notify = Notify::const_new();

fn main() -> anyhow::Result<()> {
    use std::io::IsTerminal;
    // #197: the startup record counts from here.
    ghostd::timing::mark_process_start();
    // Private desktop child. No daemon settings, logging or vault access.
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--desktop-worker")) {
        if std::env::args_os().any(|a| a == "--seat") {
            return ghostd::desktop::worker::serve(ghostd::desktop::worker::Pixels)
                .map_err(Into::into);
        }
        return ghostd::desktop::worker::serve(ghostd::desktop::worker::Native::default())
            .map_err(Into::into);
    }
    // The packaged session asks which descriptor contract this build takes.
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("desktop-session-abi")) {
        println!("{}", ghostd::desktop::compositor::ABI);
        return Ok(());
    }
    // Ghost Desktop's drawn state, for the session's top layer: it follows one
    // file and needs no settings, log, vault or session descriptors.
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("desktop-state")) {
        let args: Vec<String> = std::env::args().skip(2).collect();
        std::process::exit(ghostd::desktop::state::cli(&args, &mut std::io::stdout()));
    }
    // Ghost's own session hands its owner four descriptors at 80–83. Take
    // them before any thread or child exists (compositor/README.md).
    if ghostd::desktop::compositor::adopt() {
        eprintln!("ghostd: attached to Ghost's desktop session");
    }
    // `settings.env` first, so every command (and the log level) reads it however Ghost was
    // started: a plain `ghostd run` from a shell, or a launcher that loaded it already.
    let (settings_path, settings) = ghostd::config::load_settings_file();
    // No log line carries a password: every line is redacted against the vault's values
    // before it is written (ADR 0036), and so is what the mirror hands the desktop.
    let level = std::env::var("GHOST_LOG")
        .or_else(|_| std::env::var("GHOST_LOG_LEVEL").map(|l| l.to_lowercase()))
        // The protocol library's own INFO lines dump each in-process handshake whole.
        // `ghostd models` prints its own progress on stdout; its INFO lines would only
        // repeat it (#139).
        .unwrap_or_else(|_| {
            if std::env::args().nth(1).as_deref() == Some("models") {
                "warn".into()
            } else {
                "info,rmcp=warn".into()
            }
        });
    let mirror = LogMirror::new();
    // ADR 0074: debug mode's lines, kept for a diagnostic report only while its switch is on.
    let capture = ghostd::debug_audio::Capture::new();
    tracing_subscriber::registry()
        .with(EnvFilter::try_new(&level).unwrap_or_else(|_| EnvFilter::new("info")))
        .with(
            tracing_subscriber::fmt::layer()
                .with_writer(Redacting(std::io::stderr))
                .with_target(false)
                // Colour for a terminal only: the journal (through the shell's systemd-cat,
                // or the unit) and a log file get plain lines.
                .with_ansi(std::io::stderr().is_terminal()),
        )
        .with(mirror.clone())
        .with(capture.clone())
        .init();

    log_settings_file(&settings_path, &settings);
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None | Some("run") => run(mirror, capture),
        // ADR 0074: the operator's switch, through the running daemon
        Some("debug-audio") => std::process::exit(debug_audio(&args[1..])),
        // The desktop trial trace: the operator's switch and reader, files only
        Some("desktop-trace") => std::process::exit(desktop_trace(&args[1..])),
        // ADR 0073: a diagnostic report, as a file
        Some("diagnose") => std::process::exit(diagnose(&args[1..])),
        Some("status") => client("status", &args[1..]),
        // #196: what the memory is made of now, or its samples
        Some("memory") => std::process::exit(memory(&args[1..])),
        Some("wake") => client("wake", &args[1..]),
        Some("say") => client("say", &args[1..]),
        Some("sleep") => client("sleep", &args[1..]),
        // ADR 0057: for a keyboard shortcut of the desktop's own
        Some("listening") => client("listening", &args[1..]),
        // ADR 0077: dictation into Ghost's draft, for a keyboard shortcut (C5)
        Some("dictate") => std::process::exit(dictate(&args[1..])),
        Some("restore-volumes") => restore_volumes(),
        // ADR 0065: the retrained wake detectors, and the one-command way back
        Some("detector") => {
            let cfg = GhostdSettings::load()?;
            std::process::exit(ghostd::wake_detectors::cli(
                &args[1..],
                &cfg.data_dir,
                &cfg.settings_path,
                cfg.retrained_detector(),
                &mut std::io::stdout(),
                &mut std::io::stderr(),
            ))
        }
        Some("check") => {
            let cfg = GhostdSettings::load()?;
            std::process::exit(check(&cfg, args.get(1).is_some_and(|a| a == "--json")))
        }
        Some("push") => {
            let cfg = GhostdSettings::load()?;
            // The hook's password (ADR 0036).
            let environ: SharedEnviron = Arc::new(Mutex::new(HashMap::new()));
            let _vault = open_passwords(&cfg, operator_keyring(), Arc::clone(&environ));
            let mut secrets: HashMap<String, String> = std::env::vars().collect();
            secrets.extend(environ.lock().unwrap_or_else(|e| e.into_inner()).clone());
            std::process::exit(push_cli(
                &args[1..],
                &cfg,
                &secrets,
                &mut std::io::stdout(),
                &mut std::io::stderr(),
            ))
        }
        Some("latency") => {
            let cfg = GhostdSettings::load()?;
            std::process::exit(latency_command(
                &args[1..],
                &cfg.latency_path(),
                &mut std::io::stdout(),
                &mut std::io::stderr(),
            ))
        }
        Some("passwords") => {
            let cfg = GhostdSettings::load()?;
            let stdin = std::io::stdin();
            let mut input = stdin.lock();
            let mut out = std::io::stdout();
            let mut err = std::io::stderr();
            let tty = rustix::termios::isatty(std::io::stdin());
            let mut cli = Cli {
                stdin: &mut input,
                stdout: &mut out,
                stderr: &mut err,
                tty,
            };
            std::process::exit(passwords_cli(
                &args[1..],
                &cfg,
                operator_keyring(),
                &mut cli,
            ))
        }
        // The provider comparison reads keys only from the variables named on its
        // command line (ADR 0056), and the noisy room and the models' memory need none:
        // the vault is not opened.
        Some("perf")
            if matches!(
                args.get(1).map(String::as_str),
                Some("providers") | Some("realtime") | Some("room") | Some("memory")
            ) =>
        {
            std::process::exit(ghost_voice::perf::cli::main(&args[1..]))
        }
        Some("perf") => {
            // The model and Jev keys (ADR 0036): the vault's values into this process's
            // environment, which the harness reads, before any thread or runtime exists;
            // `child_env` keeps them from the apps it starts.
            let cfg = GhostdSettings::load()?;
            let environ: SharedEnviron = Arc::new(Mutex::new(HashMap::new()));
            let _vault = open_passwords(&cfg, operator_keyring(), Arc::clone(&environ));
            let values = environ.lock().unwrap_or_else(|e| e.into_inner()).clone();
            for (k, v) in values {
                // SAFETY: before the runtime and its threads; nothing reads the
                // environment concurrently.
                unsafe { std::env::set_var(k, v) };
            }
            std::process::exit(ghost_voice::perf::cli::main(&args[1..]))
        }
        Some("llm") => std::process::exit(llm(&args[1..])),
        // ADR 0068: the AI tools already on this computer, for the operator or a coding agent
        Some("setup") => std::process::exit(setup(&args[1..])),
        // ADR 0067: the operator's switch for error reports, and a test report
        Some("reports") => {
            let cfg = GhostdSettings::load()?;
            std::process::exit(reports(&args[1..], &cfg))
        }
        // ADR 0066: the speech models the bundle does not carry, for a desk with no display
        Some("models") => std::process::exit(speech_models(&args[1..])),
        // ADR 0064, ADR 0066: the echo canceller, from the checkout or the bundle
        Some("echo-cancel") => {
            let cfg = GhostdSettings::load()?;
            std::process::exit(echo_cancel(&args[1..], &cfg.infra_dir))
        }
        Some("mcp") => {
            let cfg = GhostdSettings::load()?;
            if args.get(1).map(String::as_str) == Some("serve") {
                std::process::exit(mcp_serve(&args[2..], &cfg))
            }
            std::process::exit(mcp_cli(
                &args[1..],
                &cfg,
                &mut std::io::stdout(),
                &mut std::io::stderr(),
            ))
        }
        // ADR 0081: the voice channel a harness starts, on stdin and stdout
        Some("voice") => std::process::exit(voice(&args[1..])),
        // ADR 0075: the `ghostd` command for the AppImage, in ~/.local/bin
        Some("command") => std::process::exit(ghostd::ghostd_command::cli(
            &args[1..],
            &ghostd::ghostd_command::Env::process(),
            &mut std::io::stdout(),
            &mut std::io::stderr(),
        )),
        // #147: what Ghost left on this computer, listed and removed by the person
        Some("uninstall") => std::process::exit(ghostd::uninstall::cli(&args[1..])),
        Some("api-schema") => {
            let doc = ghost_api::openapi::document();
            println!("{}", serde_json::to_string_pretty(&doc)?);
            Ok(())
        }
        Some("--version" | "version") => {
            let build = build_info::detect(None, None, None);
            println!("{}", build_info::describe(VERSION, &build));
            Ok(())
        }
        Some(other) => anyhow::bail!(
            "unknown command {other:?}; commands: run, status, wake, say, sleep, listening, dictate, check, models, echo-cancel, command, reports, debug-audio, desktop-trace, desktop-state, diagnose, push, latency, llm, perf, restore-volumes, passwords, mcp, voice, setup, uninstall, api-schema, version"
        ),
    }
}

/// What `settings.env` gave this command: names only, never a value (ADR 0036). Quiet at
/// info level unless something in it was not used.
fn log_settings_file(path: &std::path::Path, s: &ghost_core::environment::SettingsFile) {
    for name in &s.left_out {
        warn!(
            "settings.env: {name} is a password's name and is not read from it; passwords live in Ghost's vault (ghostd passwords set {name})"
        );
    }
    if s.already_loaded {
        tracing::debug!("settings.env: loaded by the launcher");
    } else if !s.added.is_empty() || !s.overridden.is_empty() {
        tracing::debug!(
            "settings.env: {} setting(s) from {}",
            s.added.len(),
            path.display()
        );
    }
    if !s.overridden.is_empty() {
        info!(
            "settings.env: the environment Ghost was started in sets {} over the file",
            s.overridden.join(", ")
        );
    }
}

/// `ghostd run`: the vault first (ADR 0036), since Ghost's settings read its passwords
/// from the daemon's environment; then the daemon, until SIGTERM, SIGINT or the parent
/// going away.
fn run(mirror: LogMirror, capture: ghostd::debug_audio::Capture) -> anyhow::Result<()> {
    ghostd::wind_down::block_on(run_daemon(mirror, capture), ghostd::wind_down::LIMIT)
}

async fn run_daemon(
    mirror: LogMirror,
    capture: ghostd::debug_audio::Capture,
) -> anyhow::Result<()> {
    let base = GhostdSettings::load()?;
    // ADR 0067: error reports first, so a panic anywhere after this is spooled. Redaction
    // reads the vault's values as they are loaded.
    ghostd::reports::start(Arc::new(ghostd::reports::reporter(&base.data_dir, |k| {
        std::env::var(k).ok()
    })));
    let environ: SharedEnviron = Arc::new(Mutex::new(HashMap::new()));
    // Off this runtime's thread: the keyring is a blocking client with a runtime of its
    // own (crates/ghost-core passwords), as every later open and unlock already is.
    let vault = {
        let base = base.clone();
        let environ = Arc::clone(&environ);
        let keyring = operator_keyring();
        Arc::new(
            tokio::task::spawn_blocking(move || open_passwords(&base, keyring, environ)).await?,
        )
    };
    let mut env: HashMap<String, String> = std::env::vars().collect();
    env.extend(environ.lock().unwrap_or_else(|e| e.into_inner()).clone());
    let (cfg, voice) = settings_from(&env)?;
    ghost_voice::debug::enable(voice.debug_audio);
    // #147: the echo canceller's unit stops starting once Ghost is gone.
    {
        let places = ghostd::uninstall::places(&cfg, &voice, &env);
        tokio::task::spawn_blocking(move || {
            for line in ghostd::uninstall::keep_echo_canceller_current(
                &places,
                &ghostd::uninstall::RealHands,
            ) {
                tracing::info!("echo canceller: {line}");
            }
        });
    }
    let daemon = Arc::new(
        Daemon::new(cfg, voice, Ports::live())
            .with_passwords(vault)
            .with_environ(environ)
            .with_log_mirror(mirror)
            .with_debug_capture(capture),
    );
    parent::watch(&PARENT_GONE);
    tokio::spawn({
        let stop = daemon.stop.clone();
        async move {
            shutdown_signal().await;
            stop.cancel();
        }
    });
    daemon.run().await?;
    info!("ghostd stopped");
    Ok(())
}

/// SIGINT or SIGTERM, the two ways systemd, the shell and a terminal stop the daemon; or
/// the parent the shell named going away.
async fn shutdown_signal() {
    use tokio::signal::unix::{SignalKind, signal};
    let mut term = signal(SignalKind::terminate()).expect("SIGTERM handler");
    let mut int = signal(SignalKind::interrupt()).expect("SIGINT handler");
    tokio::select! {
        _ = term.recv() => info!("SIGTERM"),
        _ = int.recv() => info!("SIGINT"),
        _ = PARENT_GONE.notified() => info!("parent gone"),
    }
}

/// Music a crash left ducked comes back: every stream `duck.json` saved goes back to its
/// exact previous volume and the file is removed (crates/ghost-audio). The shell runs
/// this before a start and after a stop (ADR 0038), so a sound stack that can't be
/// reached is said, not failed on.
fn restore_volumes() -> anyhow::Result<()> {
    let state = ghost_audio::duck::default_state_file();
    match ghost_audio::duck::restore_from_state(&state) {
        Ok(restored) if restored.is_empty() => info!("restore-volumes: nothing to restore"),
        Ok(restored) => info!("restore-volumes: {} stream(s) restored", restored.len()),
        Err(e) => warn!("restore-volumes: {e}"),
    }
    Ok(())
}

/// `ghostd setup detect|import|link|unlink` (ADR 0068), through the running daemon, which
/// holds the vault and the apps. A change asks y/N on this terminal unless `--yes`.
#[tokio::main]
async fn setup(args: &[String]) -> i32 {
    let path = default_socket_path();
    if !path.exists() {
        eprintln!(
            "ghostd is not running (no socket at {}); start Ghost first",
            path.display()
        );
        return 2;
    }
    // Running another tool's own command may take a while.
    let client = GhostClient::with_timeout(&path, std::time::Duration::from_secs(60));
    let stdin = std::io::stdin();
    let mut input = stdin.lock();
    ghostd::setup_cli::setup_cli(
        args,
        &client,
        &mut input,
        &mut std::io::stdout(),
        &mut std::io::stderr(),
    )
    .await
}

/// `ghostd debug-audio on|off|status` (ADR 0074), through the running daemon: debug mode
/// lives in its memory only.
#[tokio::main]
async fn debug_audio(args: &[String]) -> i32 {
    let path = default_socket_path();
    if !path.exists() {
        eprintln!(
            "ghostd is not running (no socket at {}); debug mode is off",
            path.display()
        );
        return 2;
    }
    let client = GhostClient::new(&path);
    ghostd::debug_audio::cli(
        args,
        &client,
        &mut std::io::stdout(),
        &mut std::io::stderr(),
    )
    .await
}

/// `ghostd desktop-trace on|off|status|clear|show`: Ghost Desktop's trial trace, a folder
/// of files the session's daemon follows. No control API route reaches it.
fn desktop_trace(args: &[String]) -> i32 {
    ghostd::desktop::trial::cli::main(args)
}

/// `ghostd memory [--history [HOURS]] [--json]` (#196), through the running daemon.
#[tokio::main]
async fn memory(args: &[String]) -> i32 {
    let path = default_socket_path();
    if !path.exists() {
        eprintln!("ghostd is not running (no socket at {})", path.display());
        return 2;
    }
    let client = GhostClient::new(&path);
    ghostd::memory_cli::cli(
        args,
        &client,
        &mut std::io::stdout(),
        &mut std::io::stderr(),
    )
    .await
}

/// `ghostd dictate start|stop|toggle|cancel|status` (ADR 0077), through the running daemon.
#[tokio::main]
async fn dictate(args: &[String]) -> i32 {
    let path = default_socket_path();
    if !path.exists() {
        eprintln!("ghostd is not running (no socket at {})", path.display());
        return 2;
    }
    let client = GhostClient::new(&path);
    ghostd::dictation::cli(
        args,
        &client,
        &mut std::io::stdout(),
        &mut std::io::stderr(),
    )
    .await
}

/// `ghostd diagnose [--out FILE] [...]` (ADR 0073).
#[tokio::main]
async fn diagnose(args: &[String]) -> i32 {
    ghostd::diagnose::cli(args, &mut std::io::stdout(), &mut std::io::stderr()).await
}

/// `ghostd llm test`: the provider check, run by the daemon that holds the vault (ADR 0056).
#[tokio::main]
async fn llm(args: &[String]) -> i32 {
    let path = default_socket_path();
    if !path.exists() {
        eprintln!("ghostd is not running (no socket at {})", path.display());
        return 2;
    }
    let client = GhostClient::new(&path);
    ghostd::llm_cli::llm_cli(
        args,
        &client,
        &mut std::io::stdout(),
        &mut std::io::stderr(),
    )
    .await
}

/// `ghostd models [list|fetch]`: the files the daemon's settings name, by the same pins
/// the app's download uses (ADR 0066). No vault: nothing here needs a password.
#[tokio::main]
async fn speech_models(args: &[String]) -> i32 {
    let env: HashMap<String, String> = std::env::vars().collect();
    match settings_from(&env) {
        Ok((_, voice)) => {
            use std::io::IsTerminal;
            let tty = std::io::stdout().is_terminal();
            ghostd::speech_models::cli(args, &voice, &mut std::io::stdout(), tty).await
        }
        Err(e) => {
            eprintln!("{e}");
            2
        }
    }
}

/// `ghostd echo-cancel [on|off|status]`: Ghost's echo canceller set up, removed, or
/// described, by the installer the checkout or the bundle carries (ADR 0066). No root.
#[tokio::main]
async fn echo_cancel(args: &[String], infra_dir: &std::path::Path) -> i32 {
    let usage = "ghostd echo-cancel [on|off|status]";
    match args.first().map(String::as_str) {
        None | Some("status") => {
            let running = ghost_api::deps::unit_active(ghostd::microphone::CANCELLER_UNIT);
            let installer = ghost_api::echo_cancel::installer(infra_dir);
            // The check `on` makes, so `status` never suggests `on` where it can't work (#138).
            let server = if running {
                ghost_api::echo_cancel::SoundServer::Unknown
            } else {
                ghost_api::echo_cancel::probe_sound_server()
            };
            for line in ghost_api::echo_cancel::status_lines(running, &installer, &server) {
                println!("{line}");
            }
            0
        }
        Some(word @ ("on" | "off")) => {
            let server = if word == "off" {
                ghost_api::echo_cancel::SoundServer::Unknown
            } else {
                ghost_api::echo_cancel::probe_sound_server()
            };
            let (ok, detail) = ghost_api::echo_cancel::run(infra_dir, word == "off", server).await;
            println!("{detail}");
            if ok { 0 } else { 1 }
        }
        Some(other) => {
            eprintln!("unknown: ghostd echo-cancel {other}; {usage}");
            2
        }
    }
}

/// `ghostd reports on|off|status|test` (ADR 0067). The vault is opened only so a test
/// report is redacted as the daemon's would be.
#[tokio::main]
async fn reports(args: &[String], cfg: &GhostdSettings) -> i32 {
    let _vault = (args.first().map(String::as_str) == Some("test")).then(|| {
        let environ: SharedEnviron = Arc::new(Mutex::new(HashMap::new()));
        open_passwords(cfg, operator_keyring(), environ)
    });
    let r = ghostd::reports::reporter(&cfg.data_dir, |k| std::env::var(k).ok());
    ghostd::reports::cli(args, &r, &mut std::io::stdout()).await
}

/// `ghostd mcp serve`: a tool's stdin and stdout to the running daemon (ADR 0048).
#[tokio::main]
async fn mcp_serve(args: &[String], cfg: &GhostdSettings) -> i32 {
    serve_cli(args, cfg).await
}

/// `ghostd voice serve`: a harness's stdin and stdout to the daemon's voice socket (ADR 0081).
/// It reads no settings and opens no vault: the socket's place is the runtime folder's.
#[tokio::main]
async fn voice(args: &[String]) -> i32 {
    ghostd::mcp::voice_channel::stdio::cli(args).await
}

/// `ghostd check`, on its own runtime: the apps connect to be described.
#[tokio::main]
async fn check(cfg: &GhostdSettings, json: bool) -> i32 {
    if json {
        return ghostd::check::check_json(cfg, operator_keyring(), &mut std::io::stdout()).await;
    }
    check_command(cfg, operator_keyring(), &mut std::io::stdout()).await
}

/// One call over the socket, the body printed as the daemon sent it; `wake` falls back
/// to the wake file when no daemon answers.
#[tokio::main]
async fn client(cmd: &str, args: &[String]) -> anyhow::Result<()> {
    let path = default_socket_path();
    if !path.exists() {
        if cmd == "wake" {
            std::fs::write(wake::wake_file_in(&runtime_dir()), "")?;
            println!("wake requested (file; daemon API not running)");
            return Ok(());
        }
        anyhow::bail!("ghostd is not running (no socket at {})", path.display());
    }
    let client = GhostClient::new(&path);
    let text = args.join(" ");
    let out = match cmd {
        "status" => client.status().await,
        "wake" => {
            client
                .wake((!text.is_empty()).then_some(text.as_str()))
                .await
        }
        "listening" => {
            let usage = "ghostd listening on|off|toggle [minutes]";
            let minutes = match args.get(1) {
                Some(m) => Some(m.parse::<u32>().with_context(|| usage.to_string())?),
                None => None,
            };
            let listening = match args.first().map(String::as_str) {
                Some("on") => true,
                Some("off") => false,
                Some("toggle") => {
                    let status = client.status().await?;
                    !status["not_listening"].is_null()
                }
                _ => anyhow::bail!("{usage}"),
            };
            client
                .set_listening(listening, minutes.filter(|_| !listening))
                .await
        }
        "say" => {
            if text.is_empty() {
                anyhow::bail!("say what? ghostd say <words>");
            }
            client.say(&text).await
        }
        _ => client.sleep().await,
    }
    .with_context(|| format!("ghostd {cmd} on {}", path.display()))?;
    println!("{}", serde_json::to_string_pretty(&out)?);
    Ok(())
}
