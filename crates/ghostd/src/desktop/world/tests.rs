use super::*;

fn app(id: &str, name: &str, generic: Option<&str>, categories: &[&str], exec: &str) -> App {
    App {
        desktop_id: id.into(),
        name: name.into(),
        generic_name: generic.map(Into::into),
        keywords: vec![],
        categories: categories.iter().map(|c| (*c).to_owned()).collect(),
        exec: exec.into(),
        startup_wm_class: None,
        terminal: false,
    }
}

/// A catalog like a stock Ubuntu desktop with the session's own tools.
fn catalog() -> Apps {
    let mut calc = app(
        "org.gnome.Calculator.desktop",
        "Calculator",
        Some("Calculator"),
        &["GNOME", "GTK", "Utility", "Calculator"],
        "gnome-calculator",
    );
    calc.keywords = vec!["calculation".into(), "arithmetic".into(), "math".into()];
    Apps {
        version: 1,
        entries: vec![
            calc,
            app(
                "org.gnome.Nautilus.desktop",
                "Files",
                Some("File Manager"),
                &["GNOME", "GTK", "Utility", "Core", "FileManager"],
                "nautilus",
            ),
            app(
                "firefox.desktop",
                "Firefox",
                Some("Web Browser"),
                &["GNOME", "GTK", "Network", "WebBrowser"],
                "firefox",
            ),
            app(
                "google-chrome.desktop",
                "Google Chrome",
                Some("Web Browser"),
                &["Network", "WebBrowser"],
                "google-chrome-stable",
            ),
            app(
                "foot.desktop",
                "Foot",
                Some("Terminal"),
                &["System", "TerminalEmulator"],
                "foot",
            ),
            app(
                "xterm.desktop",
                "XTerm",
                Some("Terminal"),
                &["System", "TerminalEmulator"],
                "xterm",
            ),
            app(
                "org.gnome.TextEditor.desktop",
                "Text Editor",
                Some("Text Editor"),
                &["GNOME", "GTK", "Utility", "TextEditor"],
                "gnome-text-editor",
            ),
            app(
                "slack.desktop",
                "Slack",
                None,
                &["Network", "InstantMessaging"],
                "slack",
            ),
        ],
        browser: Some("firefox.desktop".into()),
        files: Some("org.gnome.Nautilus.desktop".into()),
        folders: vec![
            Folder {
                name: "home".into(),
                path: "/home/person".into(),
            },
            Folder {
                name: "downloads".into(),
                path: "/home/person/Downloads".into(),
            },
            Folder {
                name: "music".into(),
                path: "/home/person/Music".into(),
            },
        ],
        sites: vec![
            Site {
                name: "grok".into(),
                url: "https://grok.com".into(),
            },
            Site {
                name: "chatgpt".into(),
                url: "https://chatgpt.com".into(),
            },
        ],
        roles: Default::default(),
        search: SEARCH.into(),
    }
}

fn win(id: u64, app_id: &str, title: &str, x: i32, stack: u32, apps: &Apps) -> Win {
    Win {
        id,
        app_id: app_id.into(),
        title: title.into(),
        output: Some(1),
        bounds: [x, 40, 600, 500],
        stack,
        desktop_id: apps.owner_of(app_id).map(|a| a.desktop_id.clone()),
        ..Win::default()
    }
}

fn desktop() -> Desktop {
    let apps = catalog();
    let mut windows = vec![
        win(
            11,
            "firefox",
            "Local calendar — Mozilla Firefox",
            0,
            0,
            &apps,
        ),
        win(12, "foot", "foot", 700, 1, &apps),
        win(
            13,
            "org.gnome.TextEditor",
            "launch-notes.txt",
            300,
            2,
            &apps,
        ),
    ];
    windows[2].focused = true;
    Desktop {
        serial: 1,
        outputs: vec![Output {
            id: 1,
            name: "HEADLESS-1".into(),
            bounds: [0, 0, 1600, 900],
            scale_milli: 1000,
            work_area: [0, 28, 1600, 872],
            focused: true,
            ..Output::default()
        }],
        windows,
        focused: Some(13),
        referenced: Some(12),
        apps: Arc::new(apps),
        ..Desktop::default()
    }
}

#[test]
fn spoken_application_names_resolve_to_installed_apps() {
    let d = desktop();
    for (phrase, best) in [
        ("the calculator", Some("org.gnome.Calculator.desktop")),
        ("calculator", Some("org.gnome.Calculator.desktop")),
        ("calc", Some("org.gnome.Calculator.desktop")),
        ("the terminal", Some("foot.desktop")),
        ("terminal", Some("foot.desktop")),
        ("files", Some("org.gnome.Nautilus.desktop")),
        ("the file manager", Some("org.gnome.Nautilus.desktop")),
        ("the browser", Some("firefox.desktop")),
        ("a web browser", Some("firefox.desktop")),
        ("chrome", Some("google-chrome.desktop")),
        ("google chrome", Some("google-chrome.desktop")),
        ("firefox", Some("firefox.desktop")),
        ("fire fox", Some("firefox.desktop")),
        ("firefocks", Some("firefox.desktop")),
        ("text editor", Some("org.gnome.TextEditor.desktop")),
        ("nautilus", Some("org.gnome.Nautilus.desktop")),
        ("slack", Some("slack.desktop")),
        ("math", Some("org.gnome.Calculator.desktop")),
        ("xterm", Some("xterm.desktop")),
    ] {
        let choice = d.app_candidates(phrase);
        assert_eq!(
            choice.best.as_deref(),
            best,
            "phrase={phrase:?} candidates={:?}",
            choice.candidates
        );
        assert!(choice.candidates.len() <= CANDIDATES, "phrase={phrase:?}");
        assert_eq!(choice.site, None, "phrase={phrase:?}");
    }
}

#[test]
fn a_site_opens_when_no_installed_app_answers() {
    let d = desktop();
    for (phrase, url) in [
        ("grok", Some("https://grok.com")),
        ("Grok", Some("https://grok.com")),
        ("chatgpt", Some("https://chatgpt.com")),
        ("example.org", Some("https://example.org")),
        ("example dot org", Some("https://example.org")),
        ("slack", None),
        ("the calculator", None),
    ] {
        let choice = d.app_candidates(phrase);
        assert_eq!(
            choice.site.as_ref().map(|s| s.url.as_str()),
            url,
            "phrase={phrase:?} best={:?}",
            choice.best
        );
        if url.is_some() {
            assert_eq!(choice.best, None, "phrase={phrase:?}");
        }
    }
}

#[test]
fn the_application_list_and_folders_are_named_by_their_own_words() {
    let d = desktop();
    for (phrase, launcher, folder) in [
        ("the finder", true, None),
        ("finder", true, None),
        ("my applications", true, None),
        ("the launcher", true, None),
        ("apps", true, None),
        ("my downloads folder", false, Some("/home/person/Downloads")),
        ("downloads", false, Some("/home/person/Downloads")),
        ("the music folder", false, Some("/home/person/Music")),
        ("music", false, None),
        ("my home folder", false, Some("/home/person")),
        ("files", false, None),
    ] {
        let choice = d.app_candidates(phrase);
        assert_eq!(choice.launcher, launcher, "phrase={phrase:?}");
        assert_eq!(
            choice.folder.as_ref().map(|f| f.path.as_str()),
            folder,
            "phrase={phrase:?}"
        );
    }
}

#[test]
fn spoken_window_phrases_rank_the_windows_they_mean() {
    let d = desktop();
    for (phrase, best) in [
        ("this", Some(13)),
        ("this window", Some(13)),
        ("it", Some(13)),
        ("that one", Some(12)),
        ("that", Some(12)),
        ("the browser", Some(11)),
        ("firefox", Some(11)),
        ("the terminal", Some(12)),
        ("foot", Some(12)),
        ("the calendar", Some(11)),
        ("the editor", Some(13)),
        ("text editor", Some(13)),
        ("the one on the left", Some(11)),
        ("the window on the right", Some(12)),
        ("fire fox", Some(11)),
        ("calculator", None),
    ] {
        let choice = d.window_candidates(phrase);
        assert_eq!(
            choice.best,
            best,
            "phrase={phrase:?} candidates={:?}",
            choice
                .candidates
                .iter()
                .map(|c| (c.id, c.score, c.why))
                .collect::<Vec<_>>()
        );
    }
}

#[test]
fn two_windows_of_one_kind_go_to_the_one_in_focus_then_the_top() {
    let mut d = desktop();
    let apps = d.apps.clone();
    d.windows.push(win(14, "foot", "foot", 900, 3, &apps));
    // The one Ghost last acted on, when it is one of them.
    assert_eq!(d.window_candidates("the terminal").best, Some(12));
    // Neither terminal is focused or referenced: the higher in the stack.
    d.referenced = None;
    let choice = d.window_candidates("the terminal");
    assert_eq!(choice.best, Some(14), "{:?}", choice.candidates);
    assert_eq!(choice.candidates.len(), 2);
    d.windows[1].focused = true;
    d.windows[2].focused = false;
    d.focused = Some(12);
    assert_eq!(d.window_candidates("the terminal").best, Some(12));
}

#[test]
fn a_running_app_is_marked_with_its_windows() {
    let d = desktop();
    let choice = d.app_candidates("firefox");
    assert_eq!(choice.candidates[0].windows, vec![11]);
    let running: Vec<&str> = d.running().iter().map(|a| a.name.as_str()).collect();
    assert_eq!(running, ["Firefox", "Foot", "Text Editor"]);
}

#[test]
fn window_classes_map_to_their_desktop_entries() {
    let apps = catalog();
    for (app_id, owner) in [
        ("firefox", Some("firefox.desktop")),
        ("org.gnome.Nautilus", Some("org.gnome.Nautilus.desktop")),
        ("org.gnome.Calculator", Some("org.gnome.Calculator.desktop")),
        ("gnome-calculator", Some("org.gnome.Calculator.desktop")),
        ("google-chrome-stable", Some("google-chrome.desktop")),
        ("foot", Some("foot.desktop")),
        ("XTerm", Some("xterm.desktop")),
        ("unknown-thing", None),
        ("", None),
    ] {
        assert_eq!(
            apps.owner_of(app_id).map(|a| a.desktop_id.as_str()),
            owner,
            "app_id={app_id:?}"
        );
    }
}

#[test]
fn sound_keys_merge_what_a_recognizer_confuses() {
    for (a, b, same) in [
        ("grok", "grock", true),
        ("nautilus", "notilus", true),
        ("firefox", "firefocks", true),
        ("slack", "slate", false),
        ("calculator", "calendar", false),
    ] {
        assert_eq!(sounds_like(a) == sounds_like(b), same, "{a} {b}");
    }
}

#[test]
fn the_site_file_adds_and_replaces_https_addresses_only() {
    let mut sites = Sites::built_in();
    sites.merge_json(
        r#"{"Grok": "https://x.ai/grok", "board": "https://example.com/b", "bad": "http://x", "evil": "javascript:alert(1)"}"#,
    );
    assert_eq!(sites.get("grok").unwrap().url, "https://x.ai/grok");
    assert_eq!(sites.get("board").unwrap().url, "https://example.com/b");
    assert_eq!(sites.get("bad"), None);
    assert_eq!(sites.get("evil"), None);
    sites.merge_json("not json");
    assert_eq!(sites.get("board").unwrap().url, "https://example.com/b");
}

#[test]
fn the_model_round_trips_with_its_catalog() {
    let d = desktop();
    let text = serde_json::to_string(&d).unwrap();
    let back: Desktop = serde_json::from_str(&text).unwrap();
    assert_eq!(back, d);
}

#[test]
fn a_site_named_exactly_beats_an_app_that_only_contains_the_word() {
    let mut d = desktop();
    let mut apps = (*d.apps).clone();
    apps.entries.push(app(
        "chatgpt-helper.desktop",
        "ChatGPT Helper",
        None,
        &["Utility"],
        "chatgpt-helper",
    ));
    d.apps = Arc::new(apps);
    for (phrase, site, best) in [
        ("chatgpt", Some("https://chatgpt.com"), None),
        ("chatgpt helper", None, Some("chatgpt-helper.desktop")),
        ("slack", None, Some("slack.desktop")),
    ] {
        let choice = d.app_candidates(phrase);
        assert_eq!(
            choice.site.as_ref().map(|s| s.url.as_str()),
            site,
            "{phrase}"
        );
        assert_eq!(choice.best.as_deref(), best, "{phrase}");
    }
    // The application is still a candidate for the decision engine.
    assert!(
        d.app_candidates("chatgpt")
            .candidates
            .iter()
            .any(|c| c.desktop_id == "chatgpt-helper.desktop")
    );
}

#[test]
fn finder_is_the_file_manager_with_the_list_as_an_alternative() {
    let d = desktop();
    for phrase in ["finder", "the finder", "open finder"] {
        let choice = d.app_candidates(phrase.trim_start_matches("open "));
        assert_eq!(
            choice.best.as_deref(),
            Some("org.gnome.Nautilus.desktop"),
            "{phrase}"
        );
        assert!(choice.launcher, "{phrase}: the list is offered too");
    }
    for phrase in [
        "my applications",
        "apps",
        "the launcher",
        "show me my applications",
        "what apps do I have",
        "list all applications",
    ] {
        let choice = d.app_candidates(phrase);
        assert!(choice.launcher, "{phrase}");
        assert_eq!(choice.best, None, "{phrase}");
    }
}

#[test]
fn roles_name_the_persons_own_applications() {
    let mut apps = catalog();
    apps.entries.push(app(
        "t3code.desktop",
        "T3 Code",
        None,
        &["Development"],
        "t3code",
    ));
    let apps = Apps::from_catalog(1, &crate::desktop::shell::Catalog::default(), "", None, "");
    assert!(apps.roles.is_empty(), "an empty catalog has no roles");
    let mut d = desktop();
    let mut with = (*d.apps).clone();
    with.entries.push(app(
        "t3code.desktop",
        "T3 Code",
        None,
        &["Development"],
        "t3code",
    ));
    with.roles.insert("terminal".into(), "xterm.desktop".into());
    with.merge_roles(r#"{"ide": "t3code.desktop", "browser": "google-chrome.desktop", "editor": "missing.desktop", "search": "https://duckduckgo.com/?q={query}"}"#);
    d.apps = Arc::new(with);
    for (phrase, best) in [
        ("my ide", Some("t3code.desktop")),
        ("my browser", Some("google-chrome.desktop")),
        ("the browser", Some("google-chrome.desktop")),
        ("my terminal", Some("xterm.desktop")),
        ("start the terminal", Some("xterm.desktop")),
    ] {
        let phrase = phrase.trim_start_matches("start ");
        assert_eq!(d.app_candidates(phrase).best.as_deref(), best, "{phrase}");
    }
    assert_eq!(
        d.apps.roles.get("editor"),
        None,
        "an entry that is not installed is ignored"
    );
    assert_eq!(
        d.apps.search_url("red shoes & socks"),
        "https://duckduckgo.com/?q=red+shoes+%26+socks"
    );
    let _ = apps;
}

#[test]
fn default_roles_come_from_the_sessions_default_applications() {
    let dir = tempfile::tempdir().unwrap();
    let apps_dir = dir.path().join("applications");
    std::fs::create_dir_all(&apps_dir).unwrap();
    for (id, name, cats) in [
        ("firefox.desktop", "Firefox", "Network;WebBrowser;"),
        ("chrome.desktop", "Chrome", "Network;WebBrowser;"),
        ("foot.desktop", "Foot", "System;TerminalEmulator;"),
        (
            "org.gnome.TextEditor.desktop",
            "Text Editor",
            "Utility;TextEditor;",
        ),
    ] {
        std::fs::write(
            apps_dir.join(id),
            format!("[Desktop Entry]\nType=Application\nName={name}\nExec=/bin/true\nCategories={cats}\n"),
        )
        .unwrap();
    }
    let catalog = crate::desktop::shell::Catalog::load_from_dirs(
        &[crate::desktop::shell::SearchDir {
            source: crate::desktop::shell::EntrySource::User,
            path: apps_dir,
        }],
        &crate::desktop::shell::LoadOptions::default(),
    );
    let apps = Apps::from_catalog(
        1,
        &catalog,
        "[Default Applications]\nx-scheme-handler/https=chrome.desktop\n",
        None,
        "",
    );
    assert_eq!(
        apps.roles.get("browser").map(String::as_str),
        Some("chrome.desktop")
    );
    assert_eq!(
        apps.roles.get("terminal").map(String::as_str),
        Some("foot.desktop")
    );
    assert_eq!(
        apps.roles.get("editor").map(String::as_str),
        Some("org.gnome.TextEditor.desktop")
    );
    assert_eq!(apps.search, SEARCH);
}

#[test]
fn a_spoken_domain_is_a_site() {
    let d = desktop();
    for (phrase, url) in [
        ("nike.com", "https://nike.com"),
        ("nike dot com", "https://nike.com"),
        ("www.example.org", "https://www.example.org"),
    ] {
        let choice = d.app_candidates(phrase);
        assert_eq!(choice.site.map(|s| s.url).as_deref(), Some(url), "{phrase}");
        assert_eq!(choice.best, None, "{phrase}");
    }
}
