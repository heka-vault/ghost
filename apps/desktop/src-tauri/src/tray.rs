//! The dictation-only system tray:
//!
//! - `Start dictation` (becomes `Finish dictation` while recording)
//! - `Cancel dictation` (enabled only while dictating)
//! - `Copy last dictation`
//! - ---
//! - `Open History` (`#/history`)
//! - `Words & Snippets` (`#/words`)
//! - `Settings…` (`#/settings`)
//! - ---
//! - `Dictation bubble: On` / `Dictation bubble: Off`
//! - `Start at login: On` / `Start at login: Off`
//! - ---
//! - `Quit Ghost`
//!
//! Plain `MenuItem`s are used everywhere (no GTK `CheckMenuItem`s) so every toggle states
//! its current state explicitly in words. The tray icon mirrors the 3 live dictation states:
//! `rest.png`, `listening.png` (green), and `writing.png` (violet).

use std::sync::Mutex;

use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{App, AppHandle, Manager, Wry};

use crate::autostart;
use crate::bridge::api_request;

/// The 3 tray icon states matching the floating dictation bubble.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Rest,
    Listening,
    Writing,
}

/// Map a live dictation `scene` to the tray icon state.
pub fn look_for_scene(scene: &str) -> Look {
    match scene {
        "starting" | "listening" => Look::Listening,
        "writing" => Look::Writing,
        _ => Look::Rest,
    }
}

fn tooltip_for_look(look: Look) -> &'static str {
    match look {
        Look::Rest => "Ghost",
        Look::Listening => "Ghost: listening",
        Look::Writing => "Ghost: writing",
    }
}

fn image(l: Look) -> Image<'static> {
    match l {
        Look::Rest => tauri::include_image!("icons/tray/rest.png"),
        Look::Listening => tauri::include_image!("icons/tray/listening.png"),
        Look::Writing => tauri::include_image!("icons/tray/writing.png"),
    }
}

/// Plain-text tray label for the dictation bubble toggle.
pub fn bubble_label(on: bool) -> &'static str {
    if on {
        "Dictation bubble: On"
    } else {
        "Dictation bubble: Off"
    }
}

/// The dictation bubble switch in the tray.
pub struct FloatTray(MenuItem<Wry>);

struct DictationTray {
    toggle: MenuItem<Wry>,
    cancel: MenuItem<Wry>,
    shown: Mutex<(&'static str, bool, bool)>,
    icon: Mutex<Look>,
}

/// Label and enabled flags for the tray's primary dictation toggle and cancel items.
fn dictation_state(scene: &str) -> (&'static str, bool, bool) {
    if scene == "listening" {
        ("Finish dictation", true, true)
    } else if crate::clipboard::dictating(scene) {
        ("Finish dictation", false, true)
    } else {
        ("Start dictation", true, false)
    }
}

/// Update the tray's dictation menu items, icon, and tooltip from the live dictation scene.
pub fn show_dictation(app: &AppHandle, scene: &str) {
    let Some(tray_state) = app.try_state::<DictationTray>() else {
        return;
    };
    let next = dictation_state(scene);
    {
        let mut shown = tray_state.shown.lock().unwrap_or_else(|e| e.into_inner());
        if *shown != next {
            *shown = next;
            let _ = tray_state.toggle.set_text(next.0);
            let _ = tray_state.toggle.set_enabled(next.1);
            let _ = tray_state.cancel.set_enabled(next.2);
        }
    }
    let next_look = look_for_scene(scene);
    let mut icon = tray_state.icon.lock().unwrap_or_else(|e| e.into_inner());
    if *icon != next_look {
        *icon = next_look;
        if let Some(tray) = app.tray_by_id("main") {
            let _ = tray.set_icon(Some(image(next_look)));
            let _ = tray.set_tooltip(Some(tooltip_for_look(next_look)));
        }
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
    let copy_last = MenuItem::with_id(app, "copy-last", "Copy last dictation", true, None::<&str>)?;
    let sep_nav = PredefinedMenuItem::separator(app)?;
    let history = MenuItem::with_id(app, "history", "Open History", true, None::<&str>)?;
    let words = MenuItem::with_id(app, "words", "Words & Snippets", true, None::<&str>)?;
    let settings = MenuItem::with_id(app, "settings", "Settings…", true, None::<&str>)?;
    let sep_switches = PredefinedMenuItem::separator(app)?;
    let bubble = MenuItem::with_id(
        app,
        "bubble",
        bubble_label(floating.settings.bubble),
        true,
        None::<&str>,
    )?;
    let login = MenuItem::with_id(
        app,
        "login",
        autostart::login_label(autostart::wanted()),
        true,
        None::<&str>,
    )?;
    let sep_quit = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, "quit", "Quit Ghost", true, None::<&str>)?;

    let floats = !matches!(floating.support, crate::floating::Support::No { .. });
    let managed_login = autostart::managed();
    let mut items: Vec<&dyn tauri::menu::IsMenuItem<Wry>> = vec![
        &toggle, &cancel, &copy_last, &sep_nav, &history, &words, &settings,
    ];
    if floats || managed_login {
        items.push(&sep_switches);
        if floats {
            items.push(&bubble);
        }
        if managed_login {
            items.push(&login);
        }
    }
    items.push(&sep_quit);
    items.push(&quit);

    let menu = Menu::with_items(app, &items)?;
    app.manage(FloatTray(bubble.clone()));
    app.manage(DictationTray {
        toggle,
        cancel,
        shown: Mutex::new(("Start dictation", true, false)),
        icon: Mutex::new(Look::Rest),
    });
    app.manage(autostart::LoginTray(login.clone()));
    TrayIconBuilder::with_id("main")
        .icon(image(Look::Rest))
        .menu(&menu)
        .tooltip(tooltip_for_look(Look::Rest))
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
            "copy-last" => crate::clipboard::copy_last(app),
            "history" => open_route(app, "#/history"),
            "words" => open_route(app, "#/words"),
            "settings" => open_route(app, "#/settings"),
            "bubble" => {
                if let Some(h) = app.try_state::<std::sync::Arc<crate::floating::Host>>() {
                    let mut s = h.status().settings;
                    s.bubble = !s.bubble;
                    let _ = bubble.set_text(bubble_label(s.bubble));
                    let _ = h.set(s);
                }
            }
            "login" => {
                let next = !autostart::wanted();
                autostart::set(app, next);
                let _ = login.set_text(autostart::login_label(next));
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .build(app)?;
    Ok(())
}

/// The dictation bubble switch moved (from Settings or here): update the tray label.
pub fn show_floating(app: &AppHandle, s: &crate::floating::Status) {
    if let Some(item) = app.try_state::<FloatTray>() {
        let _ = item.0.set_text(bubble_label(s.settings.bubble));
    }
}

/// Bring the main window to the operator: onto the workspace they are on and to the front.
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
    fn tray_look_follows_dictation_scene() {
        assert_eq!(look_for_scene(""), Look::Rest);
        assert_eq!(look_for_scene("typed"), Look::Rest);
        assert_eq!(look_for_scene("clipboard"), Look::Rest);
        assert_eq!(look_for_scene("nothing_heard"), Look::Rest);
        assert_eq!(look_for_scene("stopped"), Look::Rest);
        assert_eq!(look_for_scene("starting"), Look::Listening);
        assert_eq!(look_for_scene("listening"), Look::Listening);
        assert_eq!(look_for_scene("writing"), Look::Writing);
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

    #[test]
    fn toggle_labels_state_on_and_off_explicitly() {
        assert_eq!(bubble_label(true), "Dictation bubble: On");
        assert_eq!(bubble_label(false), "Dictation bubble: Off");
        assert_eq!(autostart::login_label(true), "Start at login: On");
        assert_eq!(autostart::login_label(false), "Start at login: Off");
    }

    /// Pixel (x, y) of a tray icon, RGBA.
    fn px(i: &Image<'_>, x: u32, y: u32) -> [u8; 4] {
        let k = ((y * i.width() + x) * 4) as usize;
        i.rgba()[k..k + 4].try_into().unwrap()
    }

    #[test]
    fn every_tray_icon_is_the_glyph_in_its_own_colour() {
        let looks = [Look::Rest, Look::Listening, Look::Writing];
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
    }
}
