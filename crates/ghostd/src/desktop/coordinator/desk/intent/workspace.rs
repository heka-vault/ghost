//! Small, named procedures. The demonstration is a fixed, read-only program,
//! never a substitute for code the speaker specified.
use super::*;
use std::sync::LazyLock;

const MANDELBROT_DEMO: &str = r##"awk 'BEGIN{for(y=-12;y<=12;y++){for(x=-52;x<=24;x++){a=b=0;for(i=0;i<40 && a*a+b*b<4;i++){t=a*a-b*b+x/24;b=2*a*b+y/12;a=t}pixel=(i==40?"#":i<7?" ":"+");printf "%s",pixel}print ""}}'"##;

fn launch(app: &world::App, role: &str) -> Bound {
    let mut step = Bound::action(Operation::Launch, role, "", Evidence::Changed);
    step.binding = Some(Binding::Launch(Launch::Open(world::Open {
        target: world::OpenTarget::App(app.desktop_id.clone()),
        new_window: false,
    })));
    step
}

/// Never type a programming assignment into a shell as though it were a
/// literal command. Only the explicit demonstration below can supply code.
pub(in crate::desktop::coordinator::desk) fn unsupported_program(
    d: &world::Desktop,
    words: &str,
) -> bool {
    static ASK: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"^(?:please )?(?:(?:open|start|launch) (?:the |my |a )?terminal (?:and )?(?:then )?)?(?:write (?:me |some |a )|(?:write|make|generate|create) (?:.* )?(?:code|program|script)\b|print |show me what you can do\b)").unwrap()
    });
    let plain = normal(words);
    (ready(d, "terminal") || plain.contains(" terminal ")) && ASK.is_match(&plain)
}

fn demonstration(d: &world::Desktop) -> Option<Plan> {
    let terminal = d.apps.in_role("terminal")?;
    let mut first = launch(terminal, "terminal");
    if let Some(Binding::Launch(Launch::Open(open))) = first.binding.as_mut() {
        open.new_window = true;
    }
    let mut plan = Plan::one("open a fresh terminal", first);
    let mut code = Bound::action(Operation::Type, MANDELBROT_DEMO, "", Evidence::Literal);
    code.binding = Some(Binding::Demo);
    let mut run = Bound::action(Operation::Activate, "press Enter", "", Evidence::Changed);
    run.binding = Some(Binding::RunDemo);
    plan.names.extend([
        "write the Mandelbrot demonstration",
        "run the demonstration",
    ]);
    plan.steps.extend([(code, false), (run, false)]);
    Some(plan)
}

/// A deliberate open-ended demonstration may contain a second adjective
/// or a disrupted sentence. The menu never offers the demo in response to
/// a programming assignment, a request for literal code or a named command.
pub(super) async fn open_ended(desk: &Desk, d: &world::Desktop, words: &str) -> Option<Plan> {
    static ASK: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"^(?:please )?(?:open|start|launch) (?:the |my |a )?terminal (?:and )?write some (?:really )?(?:advanced|impressive|interesting|complex) (?:[a-z]+ )?code (?:(?:do not|don t|dont) do anything destructive )?(?:and )?show me what you can do(?: in (?:the )?terminal)?$").unwrap()
    });
    if !ASK.is_match(&normal(words)) {
        return None;
    }
    let make = || desk.observation(d.serial, u64::MAX);
    let choice = make().select(desk.jev.as_deref()?, json!({"words":words}), "example",
        "Does the speaker leave the choice of program entirely up to the assistant? Choose specified whenever the speaker names an algorithm, topic, output, programming language, command or task.",
        json!({"example":"An open-ended invitation to demonstrate any interesting non-destructive code in the terminal.", "specified":"They specify what to write or show, or do not want code executed."}),make).await?;
    if choice != "example" {
        return None;
    }
    demonstration(d)
}

/// The recognizer can capitalize the program as the first word of a
/// sentence. Resolve only that name against installed executables when
/// staging a command for later. An exact executable, quotation, path or
/// mixed-case name takes precedence. Arguments are always the spoken span.
fn staged_line(line: &str, installed: impl Fn(&str) -> bool) -> String {
    let literal = understand::unquote(line);
    let name = line.split_whitespace().next().unwrap_or_default();
    if line == literal
        && name.as_bytes().first().is_some_and(u8::is_ascii_uppercase)
        && name
            .bytes()
            .skip(1)
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !installed(name)
    {
        let lower = name.to_ascii_lowercase();
        if installed(&lower) {
            return format!("{lower}{}", &line[name.len()..]);
        }
    }
    literal.to_owned()
}

pub(super) fn proposal(d: &world::Desktop, words: &str) -> Option<Plan> {
    static DEMO: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
        r"^(?:please )?(?:open|start|launch) (?:the |my |a )?terminal (?:and )?(?:(?:write|run) (?:some )?(?:really )?(?:advanced )?code )?(?:(?:do not|don t|dont) do anything destructive )?(?:and )?show me what you can do(?: in (?:the )?terminal)?$"
    ).unwrap()
    });
    static THREAD: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
        r"^(?:(?:open|start|launch) (?:the |my |our )?(?:ide|editor) (?:and )?)?(?:go to|select|open|we re going to work on) (?:the )?thread (?:number )?(\d+|one|two|three|four|five|six|seven|eight|nine|ten)\b"
    ).unwrap()
    });
    static EVENT: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
        r"^(?:please )?(?:move|reschedule) tomorrow s (.+?) to (monday|tuesday|wednesday|thursday|friday|saturday|sunday) at the same time$"
    ).unwrap()
    });
    static LINE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
        r"(?i)^(?:please )?(?:open|start|launch) (?:the |my |a )?terminal[.,; ]+(?:and )?(?:then )?type (.+?)[.,; ]+(?:without running it|but don['’]t run it|do not run it)[.?!]*$"
    ).unwrap()
    });
    if let Some(parts) = LINE.captures(words) {
        let line = staged_line(parts.get(1)?.as_str(), |name| {
            crate::routes::which(name).is_some()
        });
        if line.is_empty() || line.chars().any(char::is_control) {
            return None;
        }
        let mut open = launch(d.apps.in_role("terminal")?, "terminal");
        if let Some(Binding::Launch(Launch::Open(o))) = &mut open.binding {
            o.new_window = true;
        }
        let mut plan = Plan::one("open a fresh terminal", open);
        let mut type_line = Bound::action(Operation::Type, &line, "", Evidence::Literal);
        type_line.binding = Some(Binding::TerminalLine);
        plan.limits.push("run");
        plan.names.push("type the command without running it");
        plan.steps.push((type_line, false));
        return Some(plan);
    }
    let plain = normal(words);
    if DEMO.is_match(&plain) {
        return demonstration(d);
    }
    if let Some(parts) = THREAD.captures(&plain) {
        let ordinal = parts.get(1)?.as_str();
        let n = ordinal.parse::<usize>().ok().or_else(|| {
            [
                "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten",
            ]
            .iter()
            .position(|v| *v == ordinal)
            .map(|v| v + 1)
        })?;
        if !(1..=100).contains(&n) {
            return None;
        }
        let mut step = Bound::action(Operation::Activate, ordinal, "", Evidence::Changed);
        step.binding = Some(Binding::Thread(n));
        let mut plan = Plan::one("select the requested thread", step);
        if plain.starts_with("open my ide ")
            || plain.starts_with("open the ide ")
            || plain.contains(" editor ")
            || plain.starts_with("launch ")
            || plain.starts_with("start ")
        {
            let ide = d.apps.in_role("ide")?;
            plan.steps.insert(0, (launch(ide, "ide"), false));
            plan.names.insert(0, "open the development environment");
        }
        return Some(plan);
    }
    let parts = EVENT.captures(&plain)?;
    let app = d.apps.default_of("Calendar")?;
    let mut plan = Plan::one("open the calendar", launch(app, "calendar"));
    let mut change = Bound::action(
        Operation::Activate,
        parts.get(1)?.as_str(),
        parts.get(2)?.as_str(),
        Evidence::Changed,
    );
    change.binding = Some(Binding::Reschedule);
    plan.steps.push((change, false));
    plan.names.push("move the original event at the same time");
    Some(plan)
}

pub(in crate::desktop::coordinator::desk) fn ready(d: &world::Desktop, role: &str) -> bool {
    let Some(app) = d.apps.in_role(role) else {
        return false;
    };
    let Some(window) = d.focused_window() else {
        return false;
    };
    if window.desktop_id.as_deref() == Some(&app.desktop_id) || app.owns(&window.app_id) {
        return true;
    }
    // Toolkits can publish a hyphenated Wayland class for a reverse-DNS
    // desktop id. Match the complete vendor and product, never a substring.
    if window.desktop_id.is_none()
        && let Some(stem) = app.desktop_id.strip_suffix(".desktop")
        && let Some((_, qualified)) = stem.split_once('.')
        && qualified.contains('.')
        && normal(qualified).replace(' ', "") == normal(&window.app_id).replace(' ', "")
    {
        return true;
    }
    // Web IDEs can be hosted in a browser. Also require the thread list
    // when choosing and the exact selected title before continuing.
    let name = normal(&app.name);
    let title = normal(&window.title);
    role == "ide" && !name.is_empty() && (title == name || title.starts_with(&format!("{name} ")))
}

/// The worker can verify launch one model revision before the
/// coordinator receives its window. Never type against the old revision.
pub(in crate::desktop::coordinator::desk) async fn wait_for_role(
    controls: &mut dyn Controls,
    role: &str,
) -> Option<Arc<world::Desktop>> {
    let until = Instant::now() + Duration::from_secs(1);
    loop {
        if let Some(d) = snapshot::get(controls).await
            && ready(&d, role)
            && d.keyboard.is_some()
        {
            return Some(d);
        }
        if Instant::now() >= until {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
}

fn thread(view: &View, n: usize) -> Option<(String, String)> {
    let mut choices = view.labels.iter().filter_map(|l| {
        let (number, title) = l.words.trim().split_once(['.', ')', ':', ' '])?;
        let title = title.trim().trim_end_matches("[selected]").trim();
        (number.parse::<usize>().ok()? == n && !title.is_empty())
            .then(|| (l.words.clone(), title.to_owned()))
    });
    let first = choices.next()?;
    choices.next().is_none().then_some(first)
}

fn event(view: &View, title: &str, name: &str, day: &str) -> Option<String> {
    use chrono::NaiveDate;
    let date = title
        .split_whitespace()
        .find_map(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok())?;
    let tomorrow = date.succ_opt()?.format("%A").to_string().to_lowercase();
    let mut found = rows(view).filter(|line| {
        let lower = normal(line);
        lower.contains(&format!("{name} {tomorrow}")) && line.contains(':') && line.contains('-')
    });
    let row = found.next()?;
    if found.next().is_some() || view.partial || !rows(view).any(|line| normal(line) == day) {
        return None;
    }
    Some(row.into())
}

impl Desk {
    pub(in crate::desktop::coordinator::desk) async fn workspace_control(
        &mut self,
        controls: &mut dyn Controls,
        heard: &Utterance,
        step: &Bound,
        work: &mut work::Work,
    ) -> Trace {
        let failed = |line: &str| Trace {
            kind: "check",
            outcome: Some(Outcome::Refused),
            said: line.into(),
            ..Default::default()
        };
        let Some(d) = controls.world() else {
            return failed("I lost the destination window.");
        };
        let Some(win) = d.focused_window() else {
            return failed("I lost the destination window.");
        };
        let id = win.id;
        let mut picked = None;
        for _ in 0..3 {
            let Some(view) = observe(controls, Scope::Window(id)).await else {
                continue;
            };
            if !view.windows.iter().any(|w| w.id == id && w.focused) || !work.bind(&d) {
                break;
            }
            match step.binding {
                Some(Binding::Thread(n)) if ready(&d, "ide") => {
                    if let Some((label, title)) = thread(&view, n) {
                        picked = Some((label, title, view));
                        break;
                    }
                }
                Some(Binding::Reschedule) => {
                    if let Some(row) = event(&view, &win.title, &step.target, &step.destination) {
                        picked = Some(("Move Event".into(), row, view));
                        break;
                    }
                }
                _ => break,
            }
        }
        let Some((label, value, view)) = picked else {
            return failed(if matches!(step.binding, Some(Binding::Thread(_))) {
                "I couldn't identify the requested thread. I didn't send anything."
            } else {
                "I couldn't verify the event, date and time. I left it unchanged."
            });
        };
        if choices(&view, &label).1.len() != 1 {
            return failed("I couldn't identify a unique control.");
        }
        work.content.push(work::Value {
            text: value.clone(),
            source: work::Source::Screen {
                window: id,
                frame: view.frame_ns,
            },
        });
        self.early = Early {
            view: Some((view, Instant::now())),
            fresh: true,
            planned: true,
            global: true,
            ..Default::default()
        };
        let (_, mut trace) = self
            .run_reviewed(controls, Task::Click(label), heard, None)
            .await;
        // Either action can navigate. An arrow on a control from the old
        // page would now point at unrelated content.
        trace.items.clear();
        if matches!(step.binding, Some(Binding::Reschedule))
            && trace.input_ns != 0
            && trace.outcome == Some(Outcome::Unverified)
            && let Some(after) = observe(controls, Scope::Window(id)).await
            && after.frame_ns > trace.input_ns
            && after.windows.iter().any(|w| w.focused && w.id == id)
            && rows(&after).any(|row| normal(row) == "moved")
        {
            trace.effect = Some(true);
            trace.outcome = Some(Outcome::Verified);
            trace.verified_ns = after.ready_ns;
            trace.said.clear();
        }
        if matches!(step.binding, Some(Binding::Thread(_))) {
            if trace.input_ns != 0
                && matches!(trace.outcome, Some(Outcome::Verified | Outcome::Unverified))
                && controls
                    .world()
                    .is_some_and(|now| work.selected(&now, &value))
            {
                work.thread = Some(value);
                trace.outcome = Some(Outcome::Verified);
                trace.effect = Some(true);
                trace.verified_ns = now_ns();
            } else {
                trace.effect = Some(false);
                trace.said =
                    "I couldn't verify the selected thread. I didn't send anything.".into();
            }
        }
        trace
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn staged_commands_resolve_the_program_without_rewriting_arguments_or_literal_input() {
        for (spoken, expected) in [
            ("Echo Verification Complete", "echo Verification Complete"),
            ("Printf  Case-Sensitive", "printf  Case-Sensitive"),
            ("Missing command", "Missing command"),
            ("Existing --Flag", "Existing --Flag"),
            ("MyApp Name", "MyApp Name"),
            ("'Echo Quoted Text'", "Echo Quoted Text"),
            ("/bin/Echo Text", "/bin/Echo Text"),
        ] {
            let resolved = staged_line(spoken, |name| {
                matches!(name, "printf" | "echo" | "existing" | "Existing" | "myapp")
            });
            assert_eq!(resolved, expected, "{spoken}");
        }
    }

    #[test]
    fn editor_identity_uses_the_full_vendor_and_product() {
        let mut d = world::Desktop {
            focused: Some(1),
            windows: vec![world::Win {
                id: 1,
                ..Default::default()
            }],
            ..Default::default()
        };
        let apps = Arc::make_mut(&mut d.apps);
        apps.entries.push(world::App {
            desktop_id: "org.gnome.TextEditor.desktop".into(),
            ..Default::default()
        });
        apps.roles
            .insert("editor".into(), "org.gnome.TextEditor.desktop".into());
        for (id, expected) in [
            ("gnome-text-editor", true),
            ("org.gnome.TextEditor", true),
            ("another-text-editor", false),
            ("gnome-text-editor-2", false),
        ] {
            d.windows[0].app_id = id.into();
            assert_eq!(ready(&d, "editor"), expected, "{id}");
        }
    }

    #[tokio::test]
    async fn a_browser_hosted_ide_keeps_the_named_thread_after_reordering() {
        let mut d = world::Desktop {
            generation: 4,
            focused: Some(33),
            windows: vec![world::Win {
                id: 33,
                title: "Studio Code — Layout - Browser".into(),
                app_id: "browser".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let apps = Arc::make_mut(&mut d.apps);
        apps.entries.push(world::App {
            name: "Studio Code".into(),
            desktop_id: "studio.desktop".into(),
            ..Default::default()
        });
        apps.roles.insert("ide".into(), "studio.desktop".into());
        let mut task = work::Work::default();
        assert!(task.bind(&d));
        let (label, title) = thread(
            &super::super::super::queue::tests::view(&[
                "1. Cleanup [selected]",
                "2. Build",
                "3. Layout",
            ]),
            3,
        )
        .unwrap();
        assert_eq!(label, "3. Layout");
        task.thread = Some(title);
        assert!(task.same_thread(&d));
        let plan = task
            .plan_turn("Preserve the active tab. Just ask for a plan.")
            .unwrap();
        assert_eq!(plan.steps.len(), 2);
        assert_eq!(plan.steps[0].0.target, "Preserve the active tab");
        let mut seat = super::super::super::tests::Seat::default();
        let mut step = plan.steps[0].0.clone();
        d.field = Some(world::FocusedField {
            surface: 33,
            window: Some(33),
            nonempty: Some(true),
            ..Default::default()
        });
        seat.desktop = Some(Arc::new(d.clone()));
        assert!(task.prepare_turn(&mut seat, &mut step).await.is_err());
        assert_eq!(step.target, plan.steps[0].0.target);
        assert_eq!(seat.inputs, 0);
        d.field.as_mut().unwrap().nonempty = Some(false);
        seat.desktop = Some(Arc::new(d.clone()));
        task.prepare_turn(&mut seat, &mut step).await.unwrap();
        assert!(step.target.contains("plan only"));
        for other in ["Layout notes", "New layout", "Layouts"] {
            d.windows[0].title = format!("Studio Code — {other} - Browser");
            assert!(!task.same_thread(&d), "{other}");
        }
        d.windows[0].title = "Studio Code — Cleanup - Browser".into();
        assert!(!task.same_thread(&d));
        d.windows[0].title = "Unrelated — Layout - Browser".into();
        assert!(!task.same_thread(&d));
    }

    #[test]
    fn terminal_demo_prints_to_stdout_and_leaves_the_directory_empty() {
        let home = tempfile::tempdir().unwrap();
        let output = std::process::Command::new("sh")
            .args(["-c", MANDELBROT_DEMO])
            .current_dir(home.path())
            .env_clear()
            .output()
            .unwrap();
        assert!(output.status.success());
        let picture = std::str::from_utf8(&output.stdout).unwrap();
        assert_eq!(picture.lines().count(), 25);
        assert!(picture.lines().all(|line| line.len() == 77));
        assert!(picture.contains('#') && picture.contains('+'));
        assert!(home.path().read_dir().unwrap().next().is_none());
    }

    #[test]
    fn the_fixed_demo_only_answers_an_open_demonstration() {
        let mut d = world::Desktop::default();
        let apps = Arc::make_mut(&mut d.apps);
        apps.entries.push(world::App {
            desktop_id: "term.desktop".into(),
            ..Default::default()
        });
        apps.roles.insert("terminal".into(), "term.desktop".into());
        assert!(unsupported_program(
            &d,
            "Open the terminal and print the first twenty primes."
        ));
        assert!(!unsupported_program(
            &d,
            "Open the terminal and type echo hello."
        ));
        for (words, yes) in [
            (
                "Open the terminal, write some really advanced code, don't do anything destructive, show me what you can do in the terminal.",
                true,
            ),
            ("Open the terminal. Show me what you can do.", true),
            ("Show me what you can do in the terminal.", false),
            (
                "Open the terminal, write a program to print the first twenty primes, show me what you can do.",
                false,
            ),
            (
                "Open the terminal and print the first twenty primes.",
                false,
            ),
            (
                "Open my terminal and show me what you can do without running it.",
                false,
            ),
        ] {
            assert_eq!(proposal(&d, words).is_some(), yes, "{words}");
        }
    }
}
