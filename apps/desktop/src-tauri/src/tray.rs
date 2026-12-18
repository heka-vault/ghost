//! The dictation-focused system tray: Start/Finish dictation, Cancel dictation,
//! Copy/Edit/Discard draft, Show dictation bubble, Open History, Settings,
//! Stop listening / Listen again, Start at login, and Quit Ghost.
//!
//! Closing the window hides it; Quit in the tray is the one off switch (ADR 0038).
//! Stop listening closes Ghost's microphone (ADR 0057): the item turns into Listen again,
//! and the tray's icon is struck through in red until it is turned back on.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use tauri::image::Image;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{App, AppHandle, Manager, Wry};

use crate::autostart;
use crate::bridge::api_request;

/// What the daemon last said of its microphone; the tray's item and icon follow it.
pub static NOT_LISTENING: AtomicBool = AtomicBool::new(false);

/// The tray's icon, by what it shows (`look`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Rest,
    Listening,
    Reaching,
    Speaking,
    Waiting,
    Off,
}

/// What the tray shows: not listening first, then a change waiting for a yes, then the phase.
pub fn look(not_listening: bool, phase: Option<&str>, pending: bool) -> Look {
    if not_listening {
        return Look::Off;
    }
    if pending {
        return Look::Waiting;
    }
    match phase {
        Some("listening") => Look::Listening,
        Some("thinking") => Look::Reaching,
        Some("speaking") => Look::Speaking,
        _ => Look::Rest,
    }
}

fn image(l: Look) -> Image<'static> {
    match l {
        Look::Rest => tauri::include_image!("icons/tray/rest.png"),
        Look::Listening => tauri::include_image!("icons/tray/listening.png"),
        Look::Reaching => tauri::include_image!("icons/tray/reaching.png"),
        Look::Speaking => tauri::include_image!("icons/tray/speaking.png"),
        Look::Waiting => tauri::include_image!("icons/tray/waiting.png"),
        Look::Off => tauri::include_image!("icons/tray/off.png"),
    }
}

/// The tray's parts that change with the switch and the session.
pub struct ListenTray {
    item: MenuItem<Wry>,
    shown: Mutex<Option<bool>>,
    /// The last phase and pending the daemon said, and the icon on show.
    phase: Mutex<(Option<String>, bool)>,
    icon: Mutex<Option<Look>>,
}

/// The dictation bubble switch in the tray.
pub struct FloatTray(CheckMenuItem<Wry>);

struct DictationTray {
    toggle: MenuItem<Wry>,
    cancel: MenuItem<Wry>,
    shown: Mutex<(&'static str, bool, bool)>,
}

/// Label and enabled flags for the tray's primary dictation toggle and cancel items.
fn dictation_state(scene: &str) -> (&'static str, bool, bool) {
    if scene == "listening" {
        ("Finish dictation", true, true)
    } else if crate::draft::dictating(scene) {
        ("Finish dictation", false, true)
    } else {
        ("Start dictation", true, false)
    }
}

/// The draft's Copy and Discard (`crate::draft`): usable only while it holds words and no
/// dictation records. Their labels never carry the words.
struct DraftTray {
    copy: MenuItem<Wry>,
    discard: MenuItem<Wry>,
    shown: Mutex<bool>,
}

/// The draft changed, or a dictation began or ended: Copy draft and Discard draft… follow.
pub fn show_draft(app: &AppHandle, c: crate::draft::Changed) {
    let Some(tray) = app.try_state::<DraftTray>() else {
        return;
    };
    let usable = c.usable();
    let mut shown = tray.shown.lock().unwrap_or_else(|e| e.into_inner());
    if *shown != usable {
        *shown = usable;
        let _ = tray.copy.set_enabled(usable);
        let _ = tray.discard.set_enabled(usable);
    }
}

pub fn show_dictation(app: &AppHandle, scene: &str) {
    let Some(tray) = app.try_state::<DictationTray>() else {
        return;
    };
    let next = dictation_state(scene);
    let mut shown = tray.shown.lock().unwrap_or_else(|e| e.into_inner());
    if *shown != next {
        *shown = next;
        let _ = tray.toggle.set_text(next.0);
        let _ = tray.toggle.set_enabled(next.1);
        let _ = tray.cancel.set_enabled(next.2);
    }
}

fn open_route(app: &AppHandle, hash: &str) {
    show_window(app);
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.eval(format!("window.location.hash = '{hash}'"));
    }
}

pub fn build(app: &App, floating: &crate::floating::Status) -> tauri::Result<()> {
    let toggle = MenuItem::with_id(app, "dictate", "Start dictation", true, None::<&str>)?;
    let cancel = MenuItem::with_id(app, "cancel", "Cancel dictation", false, None::<&str>)?;
    let sep_draft = PredefinedMenuItem::separator(app)?;
    let copy_draft = MenuItem::with_id(app, "copy-draft", "Copy draft", false, None::<&str>)?;
    let edit_draft = MenuItem::with_id(app, "edit-draft", "Edit draft…", true, None::<&str>)?;
    let discard_draft =
        MenuItem::with_id(app, "discard-draft", "Discard draft…", false, None::<&str>)?;
    let sep_bubble = PredefinedMenuItem::separator(app)?;
    let bubble = CheckMenuItem::with_id(
        app,
        "bubble",
        "Show dictation bubble",
        true,
        floating.settings.bubble,
        None::<&str>,
    )?;
    let history = MenuItem::with_id(app, "history", "Open History", true, None::<&str>)?;
    let settings = MenuItem::with_id(app, "settings", "Settings…", true, None::<&str>)?;
    let sep_app = PredefinedMenuItem::separator(app)?;
    let listen = MenuItem::with_id(app, "listen", "Stop listening", true, None::<&str>)?;
    let login = CheckMenuItem::with_id(
        app,
        "login",
        "Start at login",
        true,
        autostart::wanted(),
        None::<&str>,
    )?;
    let quit = MenuItem::with_id(app, "quit", "Quit Ghost", true, None::<&str>)?;

    let floats = !matches!(floating.support, crate::floating::Support::No { .. });
    let mut items: Vec<&dyn tauri::menu::IsMenuItem<Wry>> = vec![
        &toggle,
        &cancel,
        &sep_draft,
        &copy_draft,
        &edit_draft,
        &discard_draft,
        &sep_bubble,
    ];
    if floats {
        items.push(&bubble);
    }
    items.extend([
        &history as &dyn tauri::menu::IsMenuItem<Wry>,
        &settings,
        &sep_app,
        &listen,
    ]);
    if autostart::managed() {
        items.push(&login);
    }
    items.push(&quit);

    let menu = Menu::with_items(app, &items)?;
    app.manage(FloatTray(bubble.clone()));
    app.manage(DictationTray {
        toggle,
        cancel,
        shown: Mutex::new(("Start dictation", true, false)),
    });
    app.manage(DraftTray {
        copy: copy_draft,
        discard: discard_draft,
        shown: Mutex::new(false),
    });
    app.manage(autostart::LoginTray(login.clone()));
    app.manage(ListenTray {
        item: listen,
        shown: Mutex::new(None),
        phase: Mutex::new((None, false)),
        icon: Mutex::new(Some(Look::Rest)),
    });
    TrayIconBuilder::with_id("main")
        .icon(image(Look::Rest))
        .menu(&menu)
        .tooltip("Ghost")
        .on_menu_event(move |app, event| match event.id.as_ref() {
            "dictate" | "cancel" => {
                let path = if event.id.as_ref() == "dictate" {
                    "/dictation/toggle"
                } else {
                    "/dictation/cancel"
                };
                tauri::async_runtime::spawn(async move {
                    let _ = api_request("POST".into(), path.into(), None).await;
                });
            }
            "copy-draft" => crate::draft::copy(app),
            "edit-draft" => crate::draft::open_editor(app, crate::draft::Open::Edit),
            "discard-draft" => crate::draft::open_editor(app, crate::draft::Open::AskDiscard),
            "bubble" => {
                if let Some(h) = app.try_state::<std::sync::Arc<crate::floating::Host>>() {
                    let mut s = h.status().settings;
                    s.bubble = bubble.is_checked().unwrap_or(false);
                    let _ = h.set(s);
                }
            }
            "history" => open_route(app, "#/history"),
            "settings" => open_route(app, "#/settings"),
            "listen" => {
                let body = format!("{{\"listening\":{}}}", NOT_LISTENING.load(Ordering::SeqCst));
                tauri::async_runtime::spawn(async move {
                    let _ = api_request("PUT".into(), "/listening".into(), Some(body)).await;
                });
            }
            "login" => {
                let on = login.is_checked().unwrap_or(true);
                autostart::set(app, on);
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .build(app)?;
    Ok(())
}

/// The daemon's status said whether it is listening: the item, the icon and the tooltip.
pub fn show_listening(app: &AppHandle, not_listening: bool) {
    NOT_LISTENING.store(not_listening, Ordering::SeqCst);
    let Some(parts) = app.try_state::<ListenTray>() else {
        return;
    };
    {
        let mut shown = parts.shown.lock().unwrap_or_else(|e| e.into_inner());
        if *shown != Some(not_listening) {
            *shown = Some(not_listening);
            let _ = parts.item.set_text(if not_listening {
                "Listen again"
            } else {
                "Stop listening"
            });
            if not_listening && let Some(tray) = app.tray_by_id("main") {
                let _ = tray.set_tooltip(Some("Ghost: not listening (mic off)"));
            }
        }
    }
    show_look(app, &parts);
}

/// The daemon said its phase (and whether a change waits for a yes): the icon follows it.
/// `None` leaves what was said before.
pub fn show_phase(app: &AppHandle, phase: Option<&str>, pending: Option<bool>) {
    let Some(parts) = app.try_state::<ListenTray>() else {
        return;
    };
    {
        let mut p = parts.phase.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(phase) = phase {
            p.0 = Some(phase.to_owned());
        }
        if let Some(pending) = pending {
            p.1 = pending;
        }
    }
    show_look(app, &parts);
}

fn show_look(app: &AppHandle, parts: &ListenTray) {
    let next = {
        let p = parts.phase.lock().unwrap_or_else(|e| e.into_inner());
        look(NOT_LISTENING.load(Ordering::SeqCst), p.0.as_deref(), p.1)
    };
    let mut icon = parts.icon.lock().unwrap_or_else(|e| e.into_inner());
    if *icon == Some(next) {
        return;
    }
    *icon = Some(next);
    if let Some(tray) = app.tray_by_id("main") {
        let _ = tray.set_icon(Some(image(next)));
    }
}

/// The dictation bubble switch moved (from Settings or here): the tray check item follows it.
pub fn show_floating(app: &AppHandle, s: &crate::floating::Status) {
    if let Some(item) = app.try_state::<FloatTray>() {
        let _ = item.0.set_checked(s.settings.bubble);
    }
}

/// Bring the main window to the operator: onto the workspace they are on and to the front.
///
/// A window that is showing but not focused may be on another workspace or behind others.
/// Raising it in place would, on GNOME, either switch the operator's workspace to it or, with
/// no activation token, only flash "Ghost is ready". Unmapping it and mapping it again makes
/// it a new window to the compositor, which puts it on the current workspace and gives it the
/// focus (docs/floating-room.md, Workspaces). Its page, scroll and drafts are kept: a
/// hidden window keeps its webview.
pub fn show_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let visible = w.is_visible().unwrap_or(false);
        let focused = w.is_focused().unwrap_or(false);
        if visible && focused {
            return;
        }
        if visible {
            let _ = w.hide();
        }
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tray_shows_not_listening_then_a_yes_then_the_phase() {
        assert_eq!(look(true, Some("speaking"), true), Look::Off);
        assert_eq!(look(false, Some("listening"), true), Look::Waiting);
        assert_eq!(look(false, Some("listening"), false), Look::Listening);
        assert_eq!(look(false, Some("thinking"), false), Look::Reaching);
        assert_eq!(look(false, Some("speaking"), false), Look::Speaking);
        assert_eq!(look(false, Some("passive"), false), Look::Rest);
        assert_eq!(look(false, None, false), Look::Rest);
    }

    #[test]
    fn dictation_toggle_and_cancel_items_follow_scene() {
        assert_eq!(dictation_state(""), ("Start dictation", true, false));
        assert_eq!(dictation_state("typed"), ("Start dictation", true, false));
        assert_eq!(
            dictation_state("starting"),
            ("Finish dictation", false, true)
        );
        assert_eq!(
            dictation_state("listening"),
            ("Finish dictation", true, true)
        );
        assert_eq!(
            dictation_state("writing"),
            ("Finish dictation", false, true)
        );
    }

    /// Pixel (x, y) of a tray icon, RGBA.
    fn px(i: &Image<'_>, x: u32, y: u32) -> [u8; 4] {
        let k = ((y * i.width() + x) * 4) as usize;
        i.rgba()[k..k + 4].try_into().unwrap()
    }

    #[test]
    fn every_tray_icon_is_the_glyph_in_its_own_colour() {
        let looks = [
            Look::Rest,
            Look::Listening,
            Look::Reaching,
            Look::Speaking,
            Look::Waiting,
            Look::Off,
        ];
        let mut middles = Vec::new();
        for l in looks {
            let i = image(l);
            assert_eq!((i.width(), i.height()), (32, 32), "{l:?}");
            // The corners are clear: a glyph, not a tile.
            assert_eq!(px(&i, 0, 0)[3], 0, "{l:?}");
            // The body at the forehead, above the eyes.
            middles.push(px(&i, 16, 6));
        }
        for (a, ma) in middles.iter().enumerate() {
            assert!(ma[3] > 200, "{:?} is drawn", looks[a]);
            for (b, mb) in middles.iter().enumerate().skip(a + 1) {
                assert_ne!(ma[..3], mb[..3], "{:?} and {:?} differ", looks[a], looks[b]);
            }
        }
        // Not listening carries the red stroke through the middle.
        let off = px(&image(Look::Off), 16, 16);
        assert!(off[0] > 150 && off[1] < 100, "red at the middle: {off:?}");
    }
}
