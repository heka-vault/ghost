//! Fixture-only planning probe. No Controls, dispatch or worker.
use super::super::skills::{Evidence, Operation};
use super::*;
use queue::Bound;
use serde_json::{Value, json};
use std::io::Write;

mod variant;

fn fixture(row: &Value) -> View {
    let names = row["labels"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect::<Vec<_>>();
    let mut view = queue::tests::view(&names);
    let modal = row["modal"] == true;
    let windows = row["windows"].as_array().unwrap();
    for (i, name) in windows.iter().enumerate() {
        let dialog = modal && i + 1 == windows.len();
        view.windows.push(seat::WindowInfo {
            id: i as u64 + 1,
            output: 1,
            focused: dialog || !modal && name == &row["focus"],
            bounds: if dialog {
                [0, 0, 300, 160]
            } else {
                [0, 0, 800, 600]
            },
            app_id: if modal {
                "fixture".into()
            } else {
                name.as_str().unwrap().to_string()
            },
            title: name.as_str().unwrap().to_string(),
        });
    }
    view
}

fn click(view: &View, label: &str) -> Option<String> {
    let nums = choices(view, label).1;
    let [n] = nums.as_slice() else { return None };
    Some(normal(&view.labels.iter().find(|l| l.number == *n)?.words))
}

fn step_name(view: &View, step: &Bound) -> Option<String> {
    use Operation::*;
    let name = normal(&step.target);
    let dest = normal(&step.destination);
    Some(match step.op {
        Activate | Send | Edit => return click(view, &step.target),
        Read if step.expect == Evidence::Source => format!("read {name}"),
        Read if step.expect == Evidence::Waiting && name == "choice" => "stop".into(),
        Read if step.expect == Evidence::Progress => "watch progress".into(),
        Read => "read".into(),
        Answer => "answer".into(),
        ShowSave => "show".into(),
        Window if step.expect == Evidence::Visible => "windows".into(),
        Window if dest == "pair visible" => dest,
        Window => {
            let name = match name.as_str() {
                "this" | "this window" | "it" => "this",
                "that one" | "that window" | "that" => "that",
                _ if view
                    .windows
                    .iter()
                    .filter(|w| normal(&w.title).contains(&name))
                    .count()
                    == 1 =>
                {
                    &name
                }
                _ => return None,
            };
            if let Some(snapshot::Binding::Window(id)) = step.binding {
                let win = view.windows.iter().find(|w| w.id == id)?;
                if (name == "this" && !win.focused)
                    || (name != "this" && name != "that" && !normal(&win.title).contains(name))
                {
                    return Some(format!("{dest} {}", normal(&win.title)));
                }
            }
            let dest = match dest.as_str() {
                "left half" => "left",
                "right half" => "right",
                "forward" => "front",
                "other screen" => "other monitor",
                _ => &dest,
            };
            format!("{dest} {name}")
        }
        Pair => format!("pair {name} {dest}"),
        Type if matches!(
            step.binding,
            Some(snapshot::Binding::Meeting(meeting::Part::Reply))
        ) =>
        {
            "fill reply and invite with meeting link".into()
        }
        Type if step.expect == Evidence::Observed
            && matches!(step.binding, Some(snapshot::Binding::Address)) =>
        {
            "type observed address".into()
        }
        Type if step.expect == Evidence::Observed => format!("reply to {name}+compose from source"),
        Type => format!("type {}", understand::unquote(&step.target)),
        Launch => match &step.binding {
            Some(snapshot::Binding::Launch(snapshot::Launch::Open(world::Open {
                target: world::OpenTarget::App(id),
                ..
            }))) => format!("launch {}", normal(id.strip_suffix(".desktop")?)),
            _ => return None,
        },
        Find if step.expect == Evidence::NextMatches => "find new rows".into(),
        Find => "find".into(),
        Move if step.expect == Evidence::Transfer
            && !review::consistent_recipient(view, &step.target) =>
        {
            return None;
        }
        Move => "move".into(),
        Scroll => "scroll".into(),
        Above => "above".into(),
        Below => "below".into(),
        Into => format!("into {dest}"),
        Stop => "stop".into(),
        _ => "draw".into(),
    })
}

async fn plan(
    desk: &Desk,
    probe: &variant::Probe,
    words: &str,
    view: &View,
    case: &Value,
    elapsed: &mut u64,
) -> Option<String> {
    let apps: Vec<String> = serde_json::from_value(case["apps"].clone()).unwrap();
    let desktop = world::Desktop {
        windows: view
            .windows
            .iter()
            .map(|w| world::Win {
                id: w.id,
                app_id: w.app_id.clone(),
                title: w.title.clone(),
                focused: w.focused,
                ..Default::default()
            })
            .collect(),
        focused: view.windows.iter().find(|w| w.focused).map(|w| w.id),
        apps: Arc::new(world::Apps {
            entries: apps
                .into_iter()
                .map(|name| world::App {
                    desktop_id: format!("{name}.desktop"),
                    name,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut menu = intent::Menu::new(words);
    if let Some((one, two, _)) = desk.durations {
        menu.pending_duration(one, two);
    }
    menu.desktop(&desktop);
    let mut d = menu.choose(desk, view, Some(&desktop)).await;
    if let Some((one, two, _)) = desk.durations
        && [one, two]
            .iter()
            .any(|m| normal(words) == format!("{m} minutes"))
        && let Some((prior, range)) = prior_choice(case)
        && let Some(mut meeting) = meeting::Meeting::new(&desktop, prior, &range.destination)
    {
        d.plan = meeting.plan(&desktop, &normal(words), true);
        d.outside = false;
        d.cut = false;
    }
    *elapsed = d.elapsed;
    if d.outside || d.cut {
        return None;
    }
    let mut actions = Vec::new();
    for (b, internal) in d.plan?.steps {
        if !internal
            || b.expect == Evidence::Waiting && b.target == "choice"
            || matches!(
                b.expect,
                Evidence::Progress | Evidence::Source | Evidence::Playback
            )
        {
            if !probe.permits(&b) {
                return None;
            }
            actions.push(step_name(view, &b)?);
        }
    }
    (!actions.is_empty()).then(|| actions.join("+"))
}

fn prior_choice(case: &Value) -> Option<(&str, Bound)> {
    let prior = case["previous"].as_str()?;
    for (_, choices) in understand::propose(prior)?.choices {
        for c in choices {
            for step in &c.skill.steps {
                if step.op == Operation::Answer && step.expect == Evidence::Choice {
                    return Some((prior, Bound::bind(&c, step)));
                }
            }
        }
    }
    None
}

#[tokio::test]
#[ignore = "live Jev with generated fixtures only, see intent_tune.py"]
async fn fixture_intent_replay() {
    let client = decide::client(Some(&std::env::var("TYPESAFE_API_KEY").unwrap()), None).unwrap();
    let probe = Arc::new(variant::Probe::new(client));
    let mut desk = Desk::new(Some(probe.clone()));
    let mut out = std::fs::File::create(std::env::var("INTENT_RESULTS").unwrap()).unwrap();
    let input = std::fs::read_to_string(std::env::var("INTENT_FIXTURES").unwrap()).unwrap();
    let mut literal = false;
    for line in input.lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let mut words = String::new();
        for segment in case["heard"].as_array().unwrap() {
            let more = segment.as_str().unwrap();
            if words.is_empty() || literal || dictation::opening(&words).is_some() {
                if !words.is_empty() {
                    words.push(' ');
                }
                words.push_str(more);
            } else {
                hear::join(&mut words, more);
            }
        }
        desk.durations = prior_choice(&case).and_then(|(_, b)| {
            let one = b.target.parse().ok()?;
            let two = queue::duration(&b.destination)?;
            (one != two).then(|| (one, two, Instant::now() + HOLD))
        });
        let view = fixture(&case);
        let start = Instant::now();
        let mut elapsed = 0;
        let segments = case["heard"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|w| w.as_str())
            .collect::<Vec<_>>();
        let got = if let Some(text) = dictation::replay_insert(&segments) {
            literal = false;
            format!("literal {text}")
        } else if words.is_empty() {
            "none".to_owned()
        } else if literal && dictation::finish(&words) {
            literal = false;
            "finish".to_owned()
        } else if literal {
            format!("literal {words}")
        } else if let Some(text) = dictation::opening(&words) {
            literal = case["heard"].as_array().unwrap().len() > 1;
            format!("literal {text}")
        } else if matches!(route(&words, None), Action::Stop(_)) {
            "stop".to_owned()
        } else {
            plan(&desk, &probe, &words, &view, &case, &mut elapsed)
                .await
                .unwrap_or_else(|| "none".into())
        };
        writeln!(
            out,
            "{}",
            json!({"case":case,"got":got,"ms":start.elapsed().as_millis(),"batch_ns":elapsed,"wire":probe.take()})
        )
        .unwrap();
    }
}
