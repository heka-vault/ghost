//! `ghostd`: Ghost's local dictation daemon and CLI.
//!
//! Subcommands:
//! - `run`                          run the dictation daemon
//! - `status`                       print daemon status JSON
//! - `dictate [start|stop|toggle|cancel|status]`
//! - `models [fetch|status]`        check or download Parakeet
//! - `passwords [list|set|delete|unlock]`
//! - `reports [on|off|status|test]`
//! - `uninstall [flags]`
//! - `check [--json]`
//! - `command install`
//! - `version`

use std::io::IsTerminal;
use std::sync::{Arc, OnceLock};

use ghost_api::GhostClient;
use ghostd::config::Config;
use ghostd::daemon::Daemon;
use tokio::sync::Notify;
use tracing_subscriber::EnvFilter;

fn init_logging(cfg: &Config) {
    let filter = EnvFilter::try_from_default_env()
        .or_else(|_| EnvFilter::try_new(&cfg.log_level))
        .unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .try_init();
}

fn usage() {
    eprintln!(
        "ghostd — Ghost local dictation daemon\n\n\
         Usage:\n  \
         ghostd run\n  \
         ghostd status\n  \
         ghostd dictate [start|stop|toggle|cancel|status]\n  \
         ghostd models [status|fetch]\n  \
         ghostd passwords [list|set <NAME>|delete <NAME>|unlock]\n  \
         ghostd reports [status|on|off|test]\n  \
         ghostd uninstall [--dry-run] [--all] [--keep-data] [--yes]\n  \
         ghostd check [--json]\n  \
         ghostd command install\n  \
         ghostd version"
    );
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = args.first().map(String::as_str) else {
        usage();
        std::process::exit(2);
    };

    if matches!(cmd, "-h" | "--help" | "help") {
        usage();
        return;
    }

    if matches!(cmd, "version" | "-V" | "--version") {
        let build = ghostd::build_info::detect(None, None, None);
        println!(
            "{}",
            ghostd::build_info::describe(ghostd::build_info::version(), &build)
        );
        return;
    }

    let cfg = Config::from_env();

    let code = match cmd {
        "run" => {
            init_logging(&cfg);
            let daemon = Daemon::new(cfg);
            let shutdown = async {
                static PARENT_GONE: OnceLock<Notify> = OnceLock::new();
                let parent_notify = PARENT_GONE.get_or_init(Notify::new);
                ghostd::parent::watch(parent_notify);

                let ctrl_c = tokio::signal::ctrl_c();
                #[cfg(unix)]
                let mut sigterm =
                    tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                        .expect("sigterm handler");
                #[cfg(unix)]
                let term = sigterm.recv();

                tokio::select! {
                    _ = ctrl_c => {}
                    _ = term => {}
                    _ = parent_notify.notified() => {}
                }
            };
            match daemon.run(shutdown).await {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("ghostd: {e}");
                    1
                }
            }
        }
        "status" => {
            let client = GhostClient::new(&cfg.api_socket);
            match client.status().await {
                Ok(v) => {
                    println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
                    0
                }
                Err(e) => {
                    eprintln!("ghostd status: {e}");
                    1
                }
            }
        }
        "dictate" => {
            let client = GhostClient::new(&cfg.api_socket);
            let sub = args.get(1).map(String::as_str);
            let verb = match sub {
                None | Some("status") => None,
                Some(v @ ("start" | "stop" | "toggle" | "cancel")) => Some(v),
                Some(other) => {
                    eprintln!(
                        "unknown dictate subcommand '{other}' (expected start|stop|toggle|cancel|status)"
                    );
                    std::process::exit(2);
                }
            };
            match client.dictation(verb).await {
                Ok(v) => {
                    println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
                    0
                }
                Err(e) => {
                    eprintln!("ghostd dictate: {e}");
                    1
                }
            }
        }
        "models" => {
            let mut out = std::io::stdout();
            let tty = out.is_terminal();
            ghostd::speech_models::cli(&args[1..], &cfg, &mut out, tty).await
        }
        "passwords" => {
            let mut out = std::io::stdout();
            ghostd::passwords::cli(&args[1..], &cfg, &mut out).await
        }
        "reports" => {
            let env: std::collections::HashMap<String, String> = std::env::vars().collect();
            let r = Arc::new(ghostd::reports::reporter(&cfg.data_dir, |k| {
                env.get(k).cloned()
            }));
            let mut out = std::io::stdout();
            ghostd::reports::cli(&args[1..], &r, &mut out).await
        }
        "uninstall" => ghostd::uninstall::cli(&args[1..]),
        "check" => {
            let json = args.iter().any(|a| a == "--json");
            let mut out = std::io::stdout();
            ghostd::check::cli(&cfg, json, &mut out)
        }
        "command" => {
            let env = ghostd::ghostd_command::Env::process();
            let mut out = std::io::stdout();
            let mut err = std::io::stderr();
            ghostd::ghostd_command::cli(&args[1..], &env, &mut out, &mut err)
        }
        "restore-volumes" => {
            let state = ghost_audio::duck::default_state_file();
            match ghost_audio::duck::restore_from_state(&state) {
                Ok(restored) if restored.is_empty() => {
                    println!("nothing to restore");
                    0
                }
                Ok(restored) => {
                    println!("restored {} stream(s)", restored.len());
                    0
                }
                Err(e) => {
                    eprintln!("restore-volumes: {e}");
                    1
                }
            }
        }
        other => {
            eprintln!("unknown subcommand '{other}'");
            usage();
            2
        }
    };

    if code != 0 {
        std::process::exit(code);
    }
}
