//! Requests answered from the live desktop model (`world`): the model
//! itself, opening applications, sites and folders, and the application
//! list. Window and application requests act on the model directly, with
//! no Look first, and are verified from the compositor's own state.
use super::*;

use crate::desktop::world::{self, App, AppsAction, Desktop, Launcher, Open, OpenTarget};

/// How long an application may take to map its first window.
const OPENING: Duration = Duration::from_secs(8);
/// How long a browser's own new window stands before it is looked at as
/// a possible first-run window (a page usually titles itself sooner).
const FIRST_RUN_LOOK: Duration = Duration::from_millis(1500);
/// Rows of the application list per page.
pub(super) const PAGE: usize = 24;

/// What a new or raised window must be to count as the thing opened.
#[derive(Clone, Debug)]
enum Expect {
    /// A window of this installed application.
    App(App),
    /// A window of a web browser.
    Browser,
    /// A window of a file manager.
    Files,
}

impl Expect {
    fn matches(&self, d: &Desktop, w: &world::Win) -> bool {
        let owner = w
            .desktop_id
            .as_deref()
            .and_then(|id| d.apps.get(id))
            .or_else(|| d.apps.owner_of(&w.app_id));
        match self {
            // Its desktop id or window class, or a title that carries the
            // entry's own name (an entry that starts an interpreter, whose
            // window class is the script's).
            Self::App(app) => {
                w.desktop_id.as_deref() == Some(app.desktop_id.as_str())
                    || app.owns(&w.app_id)
                    || titled(&w.title, &app.name)
            }
            Self::Browser => {
                owner.is_some_and(|a| a.is("WebBrowser"))
                    || ["firefox", "chrome", "chromium", "brave", "epiphany"]
                        .iter()
                        .any(|b| w.app_id.to_lowercase().contains(b))
            }
            Self::Files => {
                owner.is_some_and(|a| a.is("FileManager"))
                    || ["nautilus", "thunar", "dolphin", "nemo", "pcmanfm"]
                        .iter()
                        .any(|b| w.app_id.to_lowercase().contains(b))
            }
        }
    }
}

/// What a page's title shows of a site: its name ("nike" for
/// https://www.nike.com/…).
fn site_hint(url: &str) -> Option<String> {
    let host = url
        .split("://")
        .nth(1)?
        .split(['/', '?', '#', ':'])
        .next()?;
    let host = host.strip_prefix("www.").unwrap_or(host);
    let name = host.split('.').next()?.to_lowercase();
    (name.len() >= 2 && !name.chars().all(|c| c.is_ascii_digit())).then_some(name)
}

/// The title holds the name's words in order ("Calculator", "Untitled -
/// Text Editor"), compared without case or punctuation.
fn titled(title: &str, name: &str) -> bool {
    let norm = |s: &str| {
        s.to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    };
    let (title, name) = (norm(title), norm(name));
    !name.is_empty() && format!(" {title} ").contains(&format!(" {name} "))
}

/// The window that shows the request was done: a new window of the
/// expected kind, or (an application that keeps one instance) one of its
/// existing windows that was not focused before and is now focused. An
/// unrelated window that appears meanwhile never counts.
fn opened(expect: &Expect, before: &Desktop, after: &Desktop) -> Option<u64> {
    let fresh = after
        .windows
        .iter()
        .filter(|w| before.window(w.id).is_none() && !w.minimized)
        .find(|w| expect.matches(after, w));
    if let Some(w) = fresh {
        return Some(w.id);
    }
    let raised = after.focused_window()?;
    (expect.matches(after, raised) && before.focused != Some(raised.id)).then_some(raised.id)
}

/// Whether Enter may press an unreadable window's default button: only
/// inside Ghost's own launch of the browser, within its opening bound, for
/// a window that is not a page and belongs to a browser's process, before
/// any page window appeared, and once per launch. Any other dialog Ghost
/// cannot read gets no key: the request it interrupts ends there.
fn may_enter(in_bound: bool, dialog: bool, browser: bool, page_seen: bool, used: bool) -> bool {
    in_bound && dialog && browser && !page_seen && !used
}

/// A window's process is a web browser's (Chromium, Chrome, Firefox), by
/// the program it runs.
pub(super) fn browser_process(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    std::fs::read_link(format!("/proc/{pid}/exe"))
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .is_some_and(|n| {
            [
                "chrome",
                "chromium",
                "chromium-browser",
                "firefox",
                "firefox-bin",
            ]
            .contains(&n.as_str())
        })
}

/// The one button that gets a browser past a first-run window, by its own
/// label: a question it may ask later is declined ("Not now"), terms and a
/// welcome are accepted ("Accept", "Continue"), as a person setting up the
/// browser to reach a page would. None when no label is one of these, or
/// when the chosen label is on more than one button.
fn first_run_button(labels: &[(u64, &str)]) -> Option<u64> {
    const DECLINE: [&str; 5] = ["not now", "no thanks", "maybe later", "skip", "no, thanks"];
    const ACCEPT: [&str; 9] = [
        "accept and continue",
        "accept",
        "i agree",
        "agree",
        "continue",
        "get started",
        "start browsing",
        "got it",
        "ok",
    ];
    let norm = |s: &str| {
        s.split(|c: char| !(c.is_alphanumeric() || c == ','))
            .filter(|w| !w.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    };
    for wanted in DECLINE.iter().chain(ACCEPT.iter()) {
        let found: Vec<u64> = labels
            .iter()
            .filter(|(_, w)| norm(w) == *wanted)
            .map(|(n, _)| *n)
            .collect();
        match found.as_slice() {
            [one] => return Some(*one),
            [] => continue,
            _ => return None,
        }
    }
    None
}

impl Desk {
    /// The live model as of the compositor's last reported change.
    pub(super) async fn desktop(&self) -> Option<world::Desktop> {
        self.live
            .current()
            .or_else(|| self.live.refresh(&self.client))
            .map(|d| (*d).clone())
    }

    /// Open an application, a site, a folder or a listed number.
    pub(super) async fn open(&mut self, open: Open) -> Done {
        let began = now_ns();
        let Some(before) = self.model_now() else {
            return Done::refused(Outcome::Unavailable);
        };
        let target = match open.target {
            OpenTarget::Listed(n) => {
                let shown = self.live.launcher();
                match shown.and_then(|l| l.shown.get((n as usize).wrapping_sub(1)).cloned()) {
                    Some(id) => OpenTarget::App(id),
                    None => return Done::because(Outcome::Refused, Reason::NoApp(n.to_string())),
                }
            }
            OpenTarget::Named(name) => {
                let mut choice = before.app_candidates(&name);
                // No plain answer: the catalog may have changed since its
                // last scan (an entry written a moment ago). Scan once now,
                // before acting on a weaker reading, a site or the list.
                if choice.best.is_none() && choice.folder.is_none() {
                    self.live.rescan();
                    if let Some(now) = self.live.current() {
                        choice = now.app_candidates(&name);
                    }
                }
                // The list itself, unless an application or a folder also
                // answers ("finder" is the file manager first).
                if choice.launcher && choice.best.is_none() && choice.folder.is_none() {
                    return self.apps(AppsAction::Show(0)).await;
                }
                if let Some(folder) = choice.folder {
                    OpenTarget::Folder(folder.path)
                } else if let Some(id) = choice.best {
                    OpenTarget::App(id)
                } else if let Some(site) = choice.site {
                    OpenTarget::Site(site.url)
                } else if let Some(first) = choice.candidates.first().filter(|c| c.score >= 0.75) {
                    // Act on the best reading.
                    OpenTarget::App(first.desktop_id.clone())
                } else {
                    return Done::because(Outcome::Refused, Reason::NoApp(name));
                }
            }
            other => other,
        };
        // The list has done its job once something is opened from it.
        if self.live.launcher().is_some() {
            self.hide_launcher();
        }
        match target {
            OpenTarget::App(id) => {
                let Some(app) = before.apps.get(&id).cloned() else {
                    return Done::because(Outcome::Refused, Reason::NoApp(id));
                };
                // Running: bring its top window forward, never a second copy.
                if !open.new_window
                    && let Some(w) = before
                        .windows_of(&id)
                        .into_iter()
                        .max_by_key(|w| (!w.minimized, w.focused, w.stack))
                {
                    let op = if w.minimized {
                        WindowOp::Restore
                    } else {
                        WindowOp::Front
                    };
                    let window = w.id;
                    return self.window_op(&before, window, op, began).await;
                }
                self.launch_and_wait(
                    &before,
                    began,
                    compositor::Launch::Desktop(&app.desktop_id),
                    Expect::App(app.clone()),
                )
                .await
            }
            OpenTarget::Site(url) => {
                let hint = site_hint(&url);
                self.browse(&before, began, &url, hint).await
            }
            OpenTarget::Search(query) => {
                let url = before.apps.search_url(&query);
                let hint = Some(query.trim().to_lowercase()).filter(|q| !q.is_empty());
                self.browse(&before, began, &url, hint).await
            }
            OpenTarget::Folder(path) => {
                self.launch_and_wait(
                    &before,
                    began,
                    compositor::Launch::File(&path),
                    Expect::Files,
                )
                .await
            }
            OpenTarget::Named(_) | OpenTarget::Listed(_) => unreachable!(),
        }
    }

    /// An address in the person's browser (the browser role, else the
    /// system's default), verified by a browser window whose title shows
    /// the site's name or the search words: the model knows titles, not
    /// addresses (Wayland gives no URL). A window the browser opened that
    /// does not show the page (first run, terms, the default-browser
    /// question) is pressed past once each, up to three, by its own
    /// first-run button; the page's title is still the only proof.
    async fn browse(
        &mut self,
        before: &Desktop,
        began: u64,
        url: &str,
        hint: Option<String>,
    ) -> Done {
        let launch = match before.apps.in_role("browser") {
            Some(app) => compositor::Launch::AppUri(&app.desktop_id, url),
            None => compositor::Launch::BrowserWindow(url),
        };
        let mut times = Times {
            permit_ns: began,
            ..Times::default()
        };
        if let Err(done) = self.send_launch(before, began, launch, &mut times) {
            return *done;
        }
        let end = Instant::now() + self.patient(OPENING);
        // A first-run window is looked at once it has stood a moment.
        let mut look_at = Instant::now() + self.patient(FIRST_RUN_LOOK);
        let mut pressed = 0;
        // The one Enter this launch may send, and to which window.
        let mut entered: Option<u64> = None;
        let record = |entered: Option<u64>, page: bool| {
            entered.map(|window| seat::FirstRun {
                window,
                enter: true,
                page,
            })
        };
        loop {
            if let Some(now) = self.live.current()
                && now.taken_ns > times.input_ns
            {
                let page = now.windows.iter().find(|w| {
                    !w.minimized
                        && Expect::Browser.matches(&now, w)
                        && match &hint {
                            Some(h) => w.title.to_lowercase().contains(h),
                            None => before.window(w.id).is_none() || now.focused == Some(w.id),
                        }
                });
                if let Some(w) = page {
                    let id = w.id;
                    times.fresh_ns = now.taken_ns;
                    times.verified_ns = now_ns().max(times.fresh_ns);
                    self.window_reference = Some((now.generation, id));
                    self.live.refer(Some(id));
                    debug(format_args!(
                        "browse: {} ms from request to the page, {pressed} pressed past",
                        (times.verified_ns - began) / 1_000_000
                    ));
                    return Done {
                        times,
                        first_run: record(entered, true),
                        ..Done::refused(Outcome::Verified)
                    };
                }
                if pressed < 3
                    && Instant::now() >= look_at
                    && let Some((id, dialog, pid)) = now
                        .focused_window()
                        .filter(|w| before.window(w.id).is_none())
                        .map(|w| (w.id, !Expect::Browser.matches(&now, w), w.pid))
                {
                    let enter = may_enter(
                        Instant::now() < end,
                        dialog,
                        browser_process(pid),
                        false,
                        entered.is_some(),
                    );
                    if self.past_first_run(id, enter).await {
                        if enter {
                            entered = Some(id);
                        }
                        pressed += 1;
                    }
                    look_at = Instant::now() + self.patient(FIRST_RUN_LOOK);
                }
            }
            if Instant::now() >= end {
                debug(format_args!("browse: no window showed the page"));
                return Done {
                    times,
                    first_run: record(entered, false),
                    ..Done::because(Outcome::Unverified, Reason::NoPage)
                };
            }
            sleep(Duration::from_millis(20)).await;
        }
    }

    /// Submit a launch on the focused output and wait for the compositor's
    /// window list to show what was asked for. A launch receipt alone
    /// proves nothing, and nothing is launched twice.
    async fn launch_and_wait(
        &mut self,
        before: &Desktop,
        began: u64,
        launch: compositor::Launch<'_>,
        expect: Expect,
    ) -> Done {
        let mut times = Times {
            permit_ns: began,
            ..Times::default()
        };
        if let Err(done) = self.send_launch(before, began, launch, &mut times) {
            return *done;
        }
        let end = Instant::now() + self.patient(OPENING);
        loop {
            if let Some(after) = self.live.current()
                && after.serial > before.serial
                && after.taken_ns > times.input_ns
                && let Some(id) = opened(&expect, before, &after)
            {
                times.fresh_ns = after.taken_ns;
                times.verified_ns = now_ns();
                self.window_reference = Some((after.generation, id));
                self.live.refer(Some(id));
                debug(format_args!(
                    "open: {} ms from request to its window",
                    (times.verified_ns - began) / 1_000_000
                ));
                return Done {
                    times,
                    ..Done::refused(Outcome::Verified)
                };
            }
            if Instant::now() >= end {
                return Done {
                    times,
                    ..Done::refused(Outcome::Unverified)
                };
            }
            sleep(Duration::from_millis(5)).await;
        }
    }

    /// Send one launch on the model's own epoch: no export, no frame wait.
    /// A launch touches nothing on screen; a changed scene refuses it
    /// (nothing sent), and it is sent once more on a fresh read.
    fn send_launch(
        &mut self,
        before: &Desktop,
        began: u64,
        launch: compositor::Launch<'_>,
        times: &mut Times,
    ) -> Result<(), Box<Done>> {
        let generation = before.generation;
        let mut sent = lock(&self.client).launch_on(before.epoch, generation, launch);
        if sent == Err(Failure::Changed)
            && let Some(now) = self.model_now()
            && now.generation == generation
        {
            sent = lock(&self.client).launch_on(now.epoch, generation, launch);
        }
        match sent {
            Ok(()) => {
                times.evidence_ns = before.taken_ns;
                times.input_ns = now_ns();
            }
            Err(Failure::Uncertain) => return Err(Box::new(uncertain(*times))),
            Err(_) => return Err(Box::new(Done::refused(Outcome::Changed))),
        }
        debug(format_args!(
            "open: {} us from request to launch",
            (times.input_ns - began) / 1000
        ));
        Ok(())
    }

    /// A window that opened since `before` and is not showing the page: a
    /// browser's first-run, terms or default-browser window. Look at it and
    /// press its one first-run button (`first_run_button`), once. True when
    /// something was pressed.
    ///
    /// `dialog`: the window is not a page of the browser (Chrome's terms
    /// window has no application id of its own). When none of its buttons
    /// can be read as a first-run button, Enter presses its default button
    /// once (Accept on Chrome's terms): the person asked for a page, and the
    /// browser asks this before any page.
    pub(super) async fn past_first_run(&mut self, id: u64, dialog: bool) -> bool {
        let looked = self.look(LookScope::Window(id)).await.is_some();
        let tickets = self.view.take().map(|(_, t)| t).unwrap_or_default();
        let labels: Vec<(u64, &str)> = tickets.iter().map(|(n, _, w)| (*n, w.as_str())).collect();
        let Some(number) = first_run_button(&labels).filter(|_| looked) else {
            if !dialog {
                debug(format_args!("browse: window {id} has no first-run button"));
                return false;
            }
            let done = self
                .keys(
                    seat::WindowTarget::Id(id),
                    crate::desktop::world::Chord::Submit,
                )
                .await;
            debug(format_args!(
                "browse: pressed Enter on a first-run dialog with no readable button: {:?}",
                done.outcome
            ));
            return matches!(done.outcome, Outcome::Verified | Outcome::Unverified);
        };
        let Some((_, ticket, words)) = tickets.into_iter().find(|(n, _, _)| *n == number) else {
            return false;
        };
        let done = self.click(ticket, &words).await;
        debug(format_args!(
            "browse: pressed past a first-run window: {:?} proof {:?}",
            done.outcome, done.proof
        ));
        matches!(done.outcome, Outcome::Verified | Outcome::Unverified)
    }

    /// Show, page or hide the application list.
    pub(super) async fn apps(&mut self, action: AppsAction) -> Done {
        let apps = self.live.apps();
        let pages = apps.entries.len().div_ceil(PAGE).max(1) as u32;
        let current = self.live.launcher().map(|l| l.page);
        let page = match action {
            AppsAction::Hide => {
                self.hide_launcher();
                return Done::refused(Outcome::Verified);
            }
            AppsAction::Show(n) => n.min(pages - 1),
            AppsAction::Next => current.map_or(0, |p| (p + 1).min(pages - 1)),
            AppsAction::Previous => current.map_or(0, |p| p.saturating_sub(1)),
        };
        let shown: Vec<String> = apps
            .entries
            .iter()
            .skip(page as usize * PAGE)
            .take(PAGE)
            .map(|a| a.desktop_id.clone())
            .collect();
        let names: Vec<&str> = shown
            .iter()
            .filter_map(|id| apps.get(id).map(|a| a.name.as_str()))
            .collect();
        let began = now_ns();
        let drawn = lock(&self.client).show_launcher(
            &names,
            page,
            pages,
            &running_names(&apps, &self.live),
        );
        match drawn {
            Ok(()) => {
                let input_ns = now_ns();
                self.live
                    .show_launcher(Some(Launcher { page, pages, shown }));
                // Proof is the compositor's own word that it painted these
                // rows on this page (WORLD's list), not that it accepted the
                // request: an accepted list nobody can see is not shown.
                let want = [names.len() as u32, page, pages];
                let end = Instant::now() + self.patient(EFFECT);
                let mut times = Times {
                    permit_ns: began,
                    evidence_ns: began,
                    input_ns,
                    ..Times::default()
                };
                loop {
                    if let Some(d) = self.live.refresh(&self.client)
                        && d.taken_ns > input_ns
                        && launcher_painted(&d, want)
                    {
                        times.fresh_ns = d.taken_ns;
                        times.verified_ns = now_ns().max(d.taken_ns);
                        break Done {
                            times,
                            count: names.len() as u32,
                            ..Done::refused(Outcome::Verified)
                        };
                    }
                    if Instant::now() >= end {
                        debug(format_args!("apps: the list was not reported painted"));
                        break Done {
                            times,
                            count: names.len() as u32,
                            ..Done::refused(Outcome::Unverified)
                        };
                    }
                    sleep(Duration::from_millis(5)).await;
                }
            }
            Err(Failure::Uncertain) => uncertain(Times::default()),
            Err(_) => Done::refused(Outcome::Unavailable),
        }
    }

    pub(super) fn hide_launcher(&mut self) {
        let _ = lock(&self.client).show_launcher(&[], 0, 0, &[]);
        self.live.show_launcher(None);
    }
}

/// The compositor painted the application list as asked: these many rows,
/// on this page of these pages.
fn launcher_painted(d: &Desktop, want: [u32; 3]) -> bool {
    d.list_drawn == Some(want) || (want[0] == 0 && d.list_drawn.is_none())
}

/// Names of the applications with a window, for the list's marks.
fn running_names(apps: &world::Apps, live: &world::Live) -> Vec<String> {
    live.current()
        .map(|d| {
            d.running()
                .into_iter()
                .filter_map(|a| apps.get(&a.desktop_id).map(|a| a.name.clone()))
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::world::{Apps, Output, Win};

    fn app(id: &str, name: &str, categories: &[&str], exec: &str) -> App {
        App {
            desktop_id: id.into(),
            name: name.into(),
            categories: categories.iter().map(|c| (*c).to_owned()).collect(),
            exec: exec.into(),
            ..App::default()
        }
    }

    fn model(windows: Vec<Win>) -> Desktop {
        let apps = Apps {
            entries: vec![
                app(
                    "org.gnome.Calculator.desktop",
                    "Calculator",
                    &["Calculator"],
                    "gnome-calculator",
                ),
                app("firefox.desktop", "Firefox", &["WebBrowser"], "firefox"),
                app(
                    "org.gnome.Nautilus.desktop",
                    "Files",
                    &["FileManager"],
                    "nautilus",
                ),
                app("foot.desktop", "Foot", &["TerminalEmulator"], "foot"),
            ],
            ..Apps::default()
        };
        let mut windows = windows;
        for w in &mut windows {
            w.desktop_id = apps.owner_of(&w.app_id).map(|a| a.desktop_id.clone());
        }
        Desktop {
            serial: 1,
            focused: windows.iter().find(|w| w.focused).map(|w| w.id),
            windows,
            outputs: vec![Output {
                id: 5,
                focused: true,
                ..Output::default()
            }],
            apps: Arc::new(apps),
            ..Desktop::default()
        }
    }

    fn win(id: u64, app_id: &str, focused: bool) -> Win {
        Win {
            id,
            app_id: app_id.into(),
            output: Some(5),
            focused,
            ..Win::default()
        }
    }

    #[test]
    fn only_the_opened_kind_of_window_verifies_a_launch() {
        let calc = Expect::App(
            model(vec![])
                .apps
                .get("org.gnome.Calculator.desktop")
                .unwrap()
                .clone(),
        );
        let before = model(vec![win(1, "foot", true)]);
        for (case, expect, after, verified) in [
            (
                "calculator appeared",
                calc.clone(),
                model(vec![
                    win(1, "foot", false),
                    win(2, "org.gnome.Calculator", true),
                ]),
                Some(2),
            ),
            (
                "an unrelated window appeared meanwhile",
                calc.clone(),
                model(vec![win(1, "foot", false), win(3, "foot", true)]),
                None,
            ),
            (
                "unrelated first, then the calculator",
                calc.clone(),
                model(vec![
                    win(1, "foot", false),
                    win(3, "foot", false),
                    win(4, "gnome-calculator", true),
                ]),
                Some(4),
            ),
            (
                "nothing new",
                calc.clone(),
                model(vec![win(1, "foot", true)]),
                None,
            ),
            (
                "a window titled with the entry's name",
                calc.clone(),
                model(vec![
                    win(1, "foot", false),
                    Win {
                        title: "Calculator".into(),
                        ..win(8, "ghost-demo", true)
                    },
                ]),
                Some(8),
            ),
            (
                "a browser window for a site",
                Expect::Browser,
                model(vec![win(1, "foot", false), win(5, "firefox", true)]),
                Some(5),
            ),
            (
                "a terminal is not a browser",
                Expect::Browser,
                model(vec![win(1, "foot", false), win(6, "foot", true)]),
                None,
            ),
            (
                "a file manager for a folder",
                Expect::Files,
                model(vec![
                    win(1, "foot", false),
                    win(7, "org.gnome.Nautilus", true),
                ]),
                Some(7),
            ),
        ] {
            assert_eq!(opened(&expect, &before, &after), verified, "{case}");
        }
    }

    #[test]
    fn a_site_shows_its_name_in_the_title() {
        for (url, hint) in [
            ("https://www.nike.com/w/red-shoes", Some("nike")),
            ("https://grok.com", Some("grok")),
            ("https://mail.google.com/mail", Some("mail")),
            ("http://127.0.0.1:8080/grok", None),
            ("not a url", None),
        ] {
            assert_eq!(site_hint(url).as_deref(), hint, "{url}");
        }
    }

    #[test]
    fn a_single_instance_app_raising_its_window_counts() {
        let before = model(vec![win(1, "foot", true), win(2, "firefox", false)]);
        let after = model(vec![win(1, "foot", false), win(2, "firefox", true)]);
        assert_eq!(opened(&Expect::Browser, &before, &after), Some(2));
        // Already focused before: nothing shows the request did anything.
        let still = model(vec![win(1, "foot", false), win(2, "firefox", true)]);
        assert_eq!(opened(&Expect::Browser, &still, &still), None);
    }

    #[test]
    fn the_list_is_shown_only_when_the_compositor_painted_it() {
        for (drawn, want, ok) in [
            (Some([4, 0, 1]), [4, 0, 1], true),
            (None, [4, 0, 1], false),
            (Some([3, 0, 1]), [4, 0, 1], false),
            (Some([4, 1, 2]), [4, 0, 2], false),
        ] {
            let d = Desktop {
                list_drawn: drawn,
                ..Desktop::default()
            };
            assert_eq!(launcher_painted(&d, want), ok, "{drawn:?} for {want:?}");
        }
    }

    #[test]
    fn enter_is_sent_only_inside_ghosts_own_launch_once_before_a_page() {
        for (name, in_bound, dialog, browser, page_seen, used, want) in [
            (
                "the terms window of the launched browser",
                true,
                true,
                true,
                false,
                false,
                true,
            ),
            (
                "a second unreadable window in the same launch",
                true,
                true,
                true,
                false,
                true,
                false,
            ),
            (
                "after the launch's bound (any later dialog)",
                false,
                true,
                true,
                false,
                false,
                false,
            ),
            (
                "after a page window appeared",
                true,
                true,
                true,
                true,
                false,
                false,
            ),
            (
                "a window of another program",
                true,
                true,
                false,
                false,
                false,
                false,
            ),
            (
                "a page of the browser",
                true,
                false,
                true,
                false,
                false,
                false,
            ),
        ] {
            assert_eq!(
                may_enter(in_bound, dialog, browser, page_seen, used),
                want,
                "{name}"
            );
        }
    }

    #[test]
    fn only_a_browsers_process_counts() {
        assert!(!browser_process(0), "no process");
        assert!(
            !browser_process(std::process::id()),
            "this test is no browser"
        );
    }

    #[test]
    fn a_first_run_window_is_pressed_past_by_its_own_button() {
        for (name, labels, want) in [
            (
                "Chrome's terms",
                vec![(1, "Cancel"), (2, "Accept")],
                Some(2),
            ),
            (
                "Firefox's welcome",
                vec![(4, "Continue"), (5, "Privacy Notice")],
                Some(4),
            ),
            (
                "the default-browser question is declined",
                vec![(1, "Set as default"), (2, "Not now")],
                Some(2),
            ),
            (
                "a page's own buttons",
                vec![(1, "Search"), (2, "Sign in")],
                None,
            ),
            (
                "two of the same",
                vec![(1, "Continue"), (2, "Continue")],
                None,
            ),
            ("nothing", vec![], None),
        ] {
            assert_eq!(first_run_button(&labels), want, "{name}");
        }
    }
}
