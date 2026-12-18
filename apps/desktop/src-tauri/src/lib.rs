//! The Rust side of the Ghost desktop app: the process that runs Ghost (ADR 0038).
//!
//! It supervises `ghostd` (adopting one already on the socket), bridges the window to the
//! daemon's Unix socket, keeps a tray, starts at login, and stops everything on Quit. With
//! `--floating` the same binary is the floating room's surface instead (ADR 0059), which the
//! shell starts when the operator turns it on.

mod autostart;
mod bridge;
mod draft;
pub mod floating;
mod ghostd_command;
mod reports;
mod supervisor;
mod tray;
mod uninstall;
mod updater;
mod webkit_exit;

use std::sync::Mutex;
use std::sync::atomic::AtomicBool;

use tauri::{Emitter, Manager, RunEvent};

use supervisor::system::System;
use supervisor::{DaemonEvent, Handle, Supervisor};

/// The supervisor's handle and its last word, for a window that opens after the fact.
struct Daemon {
    handle: Mutex<Option<Handle>>,
    last: Mutex<Option<DaemonEvent>>,
}

/// The supervisor's last event, so a freshly loaded window knows where things stand.
#[tauri::command]
fn daemon_state(daemon: tauri::State<'_, Daemon>) -> Option<DaemonEvent> {
    daemon.last.lock().unwrap().clone()
}

/// The window's Start button: skip the rest of a restart delay.
#[tauri::command]
fn daemon_start(daemon: tauri::State<'_, Daemon>) -> Result<(), String> {
    match daemon.handle.lock().unwrap().as_ref() {
        Some(h) => h.start_now(),
        None => Err("Ghost is quitting.".into()),
    }
}

/// `GHOST_SHELL_ADOPT_ONLY=1`: never spawn a daemon, only adopt the one on the socket.
/// `scripts/dev.sh` sets it, since it runs the daemon itself.
fn adopt_only() -> bool {
    std::env::var("GHOST_SHELL_ADOPT_ONLY")
        .map(|v| matches!(v.as_str(), "1" | "true" | "yes"))
        .unwrap_or(false)
}

fn start_supervisor(app: &tauri::AppHandle) -> Handle {
    let system = System::from_env();
    eprintln!(
        "ghost: daemon {}; socket {}; output {}",
        system.ghostd.display(),
        system.socket.display(),
        match &system.output {
            supervisor::system::Output::Journal => "journal (systemd-cat -t ghostd)".to_string(),
            supervisor::system::Output::File(p) => p.display().to_string(),
        }
    );
    let emitter = app.clone();
    let sup = Supervisor::new(system, adopt_only(), move |e| {
        eprintln!("ghost: daemon {e:?}");
        reports::on_daemon_event(e);
        if let Some(d) = emitter.try_state::<Daemon>() {
            *d.last.lock().unwrap() = Some(e.clone());
        }
        let _ = emitter.emit("ghost://daemon", e);
    });
    supervisor::spawn_thread(sup)
}

/// Stop the daemon the shell runs; idempotent, so both exit events may call it.
fn stop_daemon(app: &tauri::AppHandle) {
    if let Some(d) = app.try_state::<Daemon>()
        && let Some(h) = d.handle.lock().unwrap().take()
    {
        h.stop();
    }
}

/// An editor or terminal that is itself an AppImage (T3 Code, Cursor) hands its `APPIMAGE`
/// and `APPDIR` to every program started from its shell. Tauri's `Env` takes `APPIMAGE` as
/// this app's own file: the login item started that AppImage instead of Ghost (#178), and
/// the updater would replace it. Whatever `ghost_core::appimage` says is not Ghost's own is
/// removed before Tauri, the daemon or any child reads the environment.
fn drop_another_programs_appimage() {
    for key in ghost_api::appimage::foreign() {
        eprintln!("ghost: {key} names another program's AppImage; ignored");
        // SAFETY: the first thing `main` does, before any thread starts.
        unsafe { std::env::remove_var(key) };
    }
}

/// The app's one context (its config and the window's assets, embedded once).
fn context() -> tauri::Context<tauri::Wry> {
    tauri::generate_context!()
}

pub fn run() {
    drop_another_programs_appimage();
    // ADR 0075: `Ghost.AppImage ghostd <args>` runs the bundled daemon's command line, so a
    // person with the AppImage has `ghostd` too (and `ghostd command install` puts it on the
    // PATH). Only as the first argument; nothing else of the app starts.
    if std::env::args().nth(1).as_deref() == Some(ghostd_command::ARG) {
        ghostd_command::exec_ghostd(std::env::args_os().skip(2));
    }
    if std::env::args().any(|a| a == floating::CHECK_ARG) {
        #[cfg(target_os = "linux")]
        floating::surface::check();
        return;
    }
    if std::env::args().any(|a| a == floating::ARG) {
        #[cfg(target_os = "linux")]
        {
            // ADR 0067: the floating room's own panics, and its page's errors.
            reports::start(ghost_reports::Component::Floating);
            let mut ctx = context();
            // The surface has its own window and no main one.
            ctx.config_mut().app.windows.clear();
            floating::surface::run(ctx);
        }
        return;
    }
    // ADR 0067: the shell's panics, the window's errors, the daemon's start and exits.
    reports::start(ghost_reports::Component::Shell);
    // Construct the main webview hidden so even the first frame at login
    // cannot steal the keyboard. The draft is the tray's (`draft.rs`), not the window's.
    let mut ctx = context();
    for window in &mut ctx.config_mut().app.windows {
        window.visible = false;
    }
    let app = tauri::Builder::default()
        // First, so a second launch hands off and exits before anything else starts.
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            if !args.iter().any(|a| a == "--hidden") {
                tray::show_window(app);
            }
        }))
        .plugin(tauri_plugin_opener::init())
        // ADR 0066: the window's "Update and restart" (updater.rs); the endpoint and the
        // public key are tauri.conf.json's.
        .plugin(tauri_plugin_updater::Builder::new().build())
        // At login the app starts in the tray; Open Ghost shows the window.
        .plugin(
            tauri_plugin_autostart::Builder::new()
                .arg("--hidden")
                .build(),
        )
        .manage(bridge::EventsRunning(std::sync::Arc::new(AtomicBool::new(
            false,
        ))))
        .manage(Daemon {
            handle: Mutex::new(None),
            last: Mutex::new(None),
        })
        // The one unsent draft, held by the tray's process (`draft.rs`), in memory only.
        .manage(draft::Drafts::default())
        .invoke_handler(tauri::generate_handler![
            bridge::api_request,
            bridge::events_start,
            draft::draft_get,
            draft::draft_set,
            draft::draft_discard,
            draft::draft_copy,
            draft::clipboard_copy,
            daemon_state,
            daemon_start,
            floating::floating_status,
            floating::floating_set,
            floating::floating_first_meeting,
            updater::update_view,
            updater::update_check,
            updater::update_set_check,
            updater::update_install,
            updater::update_cancel,
            reports::report_page_error,
            uninstall::remove_ghost,
            ghostd_command::ghostd_command_status,
            ghostd_command::ghostd_command_install,
            autostart::login_status,
            autostart::login_set
        ])
        .setup(|app| {
            let floating = floating::setup(app.handle());
            tray::build(app, &floating.status())?;
            draft::capability(app.handle())?;
            // The draft's notes arrive whether or not a window has loaded.
            bridge::spawn_events(app.handle(), &app.state::<bridge::EventsRunning>());
            if let Some(w) = app.get_webview_window("main") {
                floating.main_active(w.is_focused().unwrap_or(false));
            }
            let returning = app
                .path()
                .data_dir()
                .is_ok_and(|dir| dir.join("ghost/dictation.json").is_file());
            if !std::env::args().any(|a| a == "--hidden")
                && (!returning || std::env::args().any(|a| a == "--show"))
            {
                tray::show_window(app.handle());
            }
            autostart::apply(app.handle());
            // ADR 0067: which uploaded source map each page script belongs to.
            reports::load_page_chunks(app.handle());
            app.manage(updater::Updater::new(app.handle()));
            updater::start(app.handle());
            let handle = start_supervisor(app.handle());
            *app.state::<Daemon>().handle.lock().unwrap() = Some(handle);
            // Logout or a terminal's Ctrl+C: the same clean stop as Quit.
            let signalled = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                use tokio::signal::unix::{SignalKind, signal};
                let (Ok(mut term), Ok(mut int)) = (
                    signal(SignalKind::terminate()),
                    signal(SignalKind::interrupt()),
                ) else {
                    return;
                };
                tokio::select! {
                    _ = term.recv() => eprintln!("ghost: SIGTERM"),
                    _ = int.recv() => eprintln!("ghost: SIGINT"),
                }
                signalled.exit(0);
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            let host = window
                .app_handle()
                .try_state::<std::sync::Arc<floating::Host>>();
            match event {
                // Closing the window keeps the tray alive; Quit in the tray exits.
                tauri::WindowEvent::CloseRequested { api, .. } if window.label() == "main" => {
                    let _ = window.hide();
                    api.prevent_close();
                    if let Some(h) = host {
                        h.main_active(false);
                    }
                }
                // The draft's editor hides too, so an edit on its way is still written and its
                // page is there when the tray opens it again. The draft itself is the tray's.
                tauri::WindowEvent::CloseRequested { api, .. }
                    if window.label() == draft::EDITOR =>
                {
                    let _ = window.hide();
                    api.prevent_close();
                }
                // The floating room leaves a session to the window the operator is using.
                tauri::WindowEvent::Focused(focused) if window.label() == "main" => {
                    if let Some(h) = host {
                        h.main_active(*focused);
                    }
                }
                _ => {}
            }
        })
        .build(ctx)
        .expect("error while building Ghost");
    app.run(|app, event| match event {
        // Quit: the daemon goes down with the shell, before the process ends.
        RunEvent::ExitRequested { .. } => stop_daemon(app),
        // Then the window's web-content process, which would otherwise abort in Mesa's exit
        // handlers one quit in several (#115). An update's restart passes here too.
        RunEvent::Exit => {
            stop_daemon(app);
            let ended = webkit_exit::end_web_processes();
            eprintln!("ghost: exiting ({ended} web process(es) ended)");
        }
        _ => {}
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn another_programs_appimage_is_dropped_before_anything_reads_the_environment() {
        // #178: Tauri's `Env`, the login item and the updater take `APPIMAGE` as the app's;
        // the drop is only sound while no thread runs. Both hold only as `run`'s first line.
        let src = include_str!("lib.rs");
        let body = src
            .split_once("pub fn run() {")
            .expect("run")
            .1
            .trim_start();
        assert!(
            body.starts_with("drop_another_programs_appimage();"),
            "run() begins: {}",
            &body[..body.len().min(80)]
        );
    }
}
