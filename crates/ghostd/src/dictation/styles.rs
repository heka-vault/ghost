//! Per-app style buckets for automatic tidy-level adaptation.
//!
//! Classifies the focused application's `app_id` / `wm_class` into `Code`, `Chat`, `Writing`,
//! or `Default`, honoring explicit operator overrides first.

use std::collections::HashSet;

use ghost_api::dictation::{AppStyleOverride, PerAppStyles, STYLE_OVERRIDES_MAX, StyleBucket};

const CODE_APPS: &[&str] = &[
    // Terminals
    "gnome-terminal",
    "gnome-terminal-server",
    "org.gnome.terminal",
    "kgx",
    "org.gnome.console",
    "alacritty",
    "kitty",
    "wezterm",
    "org.wezfurlong.wezterm",
    "foot",
    "konsole",
    "org.kde.konsole",
    "ghostty",
    "com.mitchellh.ghostty",
    // IDEs & editors
    "code",
    "code-oss",
    "vscodium",
    "cursor",
    "t3-code",
    "t3code",
    "zed",
    "dev.zed.zed",
    "jetbrains",
    "neovim",
    "nvim",
    "helix",
];

const CHAT_APPS: &[&str] = &[
    "slack",
    "com.slack.slack",
    "discord",
    "com.discordapp.discord",
    "vesktop",
    "dev.vencord.vesktop",
    "telegram",
    "telegramdesktop",
    "org.telegram.desktop",
    "signal",
    "org.signal.signal",
    "element",
    "im.riot.riot",
    "whatsapp",
    "messages",
];

const WRITING_APPS: &[&str] = &[
    "thunderbird",
    "org.mozilla.thunderbird",
    "geary",
    "org.gnome.geary",
    "evolution",
    "org.gnome.evolution",
    "obsidian",
    "md.obsidian.obsidian",
    "notion",
    "libreoffice",
    "firefox",
    "org.mozilla.firefox",
    "google-chrome",
    "chromium",
    "chromium-browser",
    "brave",
    "brave-browser",
    "gnome-text-editor",
    "org.gnome.texteditor",
];

/// Normalize an `app_id` or `wm_class` for case-insensitive matching (strips `.desktop`).
pub fn normalize_app_id(raw: &str) -> String {
    let s = raw.trim().to_ascii_lowercase();
    s.strip_suffix(".desktop").unwrap_or(&s).to_string()
}

/// Sanitize and bound a [`PerAppStyles`] payload for persistence.
pub fn styles_ok(styles: &PerAppStyles) -> PerAppStyles {
    let mut seen: HashSet<String> = HashSet::new();
    let mut overrides = Vec::new();
    for ov in &styles.overrides {
        let app_id = super::cleanup::sanitize(&ov.app_id);
        if app_id.is_empty() || app_id.chars().count() > 128 {
            continue;
        }
        let key = normalize_app_id(&app_id);
        if key.is_empty() || !seen.insert(key) {
            continue;
        }
        overrides.push(AppStyleOverride {
            app_id: app_id.to_string(),
            bucket: ov.bucket,
        });
        if overrides.len() == STYLE_OVERRIDES_MAX {
            break;
        }
    }
    PerAppStyles {
        enabled: styles.enabled,
        code_level: styles.code_level.min(100),
        chat_level: styles.chat_level.min(100),
        writing_level: styles.writing_level.min(100),
        overrides,
    }
}

/// Classify `app_id` into a [`StyleBucket`], checking explicit `overrides` first.
pub fn classify_app(app_id: &str, overrides: &[AppStyleOverride]) -> StyleBucket {
    let norm = normalize_app_id(app_id);
    if norm.is_empty() {
        return StyleBucket::Default;
    }

    for ov in overrides {
        if normalize_app_id(&ov.app_id) == norm {
            return ov.bucket;
        }
    }

    if matches_any(&norm, CODE_APPS)
        || norm.starts_with("jetbrains-")
        || norm.contains(".jetbrains.")
    {
        return StyleBucket::Code;
    }
    if matches_any(&norm, CHAT_APPS) {
        return StyleBucket::Chat;
    }
    if matches_any(&norm, WRITING_APPS) || norm.starts_with("libreoffice-") {
        return StyleBucket::Writing;
    }

    StyleBucket::Default
}

fn matches_any(norm: &str, list: &[&str]) -> bool {
    let last_segment = norm.rsplit('.').next().unwrap_or(norm);
    list.iter()
        .any(|&candidate| norm == candidate || last_segment == candidate)
}

/// Resolve the style bucket and effective tidy level for an optional detected `app_id`.
///
/// When `styles.enabled` is true and `app_id` maps to `Code`, `Chat`, or `Writing`, the
/// bucket's configured level is used; otherwise `global_level` is returned.
pub fn resolve(styles: &PerAppStyles, global_level: u8, app_id: Option<&str>) -> (StyleBucket, u8) {
    let bucket = app_id
        .map(|id| classify_app(id, &styles.overrides))
        .unwrap_or(StyleBucket::Default);
    let global = global_level.min(100);
    if !styles.enabled {
        return (bucket, global);
    }
    let level = match bucket {
        StyleBucket::Code => styles.code_level.min(100),
        StyleBucket::Chat => styles.chat_level.min(100),
        StyleBucket::Writing => styles.writing_level.min(100),
        StyleBucket::Default => global,
    };
    (bucket, level)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_classifier_maps_code_chat_writing_and_default() {
        for app in [
            "gnome-terminal",
            "org.gnome.Terminal.desktop",
            "kgx",
            "org.gnome.Console.desktop",
            "alacritty",
            "Alacritty.desktop",
            "kitty",
            "wezterm",
            "foot",
            "konsole",
            "ghostty",
            "com.mitchellh.ghostty.desktop",
            "code",
            "code.desktop",
            "cursor",
            "t3-code",
            "zed",
            "dev.zed.Zed.desktop",
            "jetbrains-idea.desktop",
            "jetbrains-rustrover",
            "neovim",
            "helix",
        ] {
            assert_eq!(classify_app(app, &[]), StyleBucket::Code, "{app}");
        }

        for app in [
            "slack",
            "com.slack.Slack.desktop",
            "discord",
            "vesktop",
            "telegram",
            "org.telegram.desktop.desktop",
            "signal",
            "element",
            "whatsapp",
            "messages",
        ] {
            assert_eq!(classify_app(app, &[]), StyleBucket::Chat, "{app}");
        }

        for app in [
            "thunderbird",
            "geary",
            "evolution",
            "obsidian",
            "md.obsidian.Obsidian.desktop",
            "notion",
            "libreoffice-writer.desktop",
            "firefox",
            "org.mozilla.firefox.desktop",
            "google-chrome",
            "chromium",
            "brave-browser",
            "gnome-text-editor",
            "org.gnome.TextEditor.desktop",
        ] {
            assert_eq!(classify_app(app, &[]), StyleBucket::Writing, "{app}");
        }

        assert_eq!(classify_app("unknown-app", &[]), StyleBucket::Default);
        assert_eq!(classify_app("", &[]), StyleBucket::Default);
    }

    #[test]
    fn overrides_and_bucket_level_resolution() {
        let mut styles = PerAppStyles {
            enabled: true,
            code_level: 15,
            chat_level: 45,
            writing_level: 75,
            overrides: vec![
                AppStyleOverride {
                    app_id: "firefox.desktop".into(),
                    bucket: StyleBucket::Code,
                },
                AppStyleOverride {
                    app_id: "custom-notes".into(),
                    bucket: StyleBucket::Writing,
                },
                AppStyleOverride {
                    app_id: "slack".into(),
                    bucket: StyleBucket::Default,
                },
            ],
        };
        assert_eq!(
            resolve(&styles, 80, Some("firefox")),
            (StyleBucket::Code, 15)
        );
        assert_eq!(
            resolve(&styles, 80, Some("custom-notes.desktop")),
            (StyleBucket::Writing, 75)
        );
        assert_eq!(
            resolve(&styles, 80, Some("slack.desktop")),
            (StyleBucket::Default, 80)
        );
        assert_eq!(
            resolve(&styles, 80, Some("discord")),
            (StyleBucket::Chat, 45)
        );
        assert_eq!(resolve(&styles, 80, None), (StyleBucket::Default, 80));

        // Disabled falls back to global tidy level.
        styles.enabled = false;
        assert_eq!(
            resolve(&styles, 80, Some("alacritty")),
            (StyleBucket::Code, 80)
        );
    }
}
